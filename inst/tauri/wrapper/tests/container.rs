//! The container tests, run against the fake engine
//! (`examples/fake_docker.rs`). The first ones check
//! the fake itself: that it answers as each engine, refuses what a real one
//! refuses, and keeps its containers in its daemon rather than in the client
//! that ran them. The rest drive the container backend against it.

mod common;

use std::env::consts::EXE_SUFFIX;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};
use shinytauri_wrapper::backend::container::{
    AppSource, Container, ContainerLimits, ContainerSettings, LineSink, app_line_sink, recorded,
    remove_recorded_container,
};
use shinytauri_wrapper::backend::{self, Backend, StartError, UsageTarget};
use shinytauri_wrapper::container::EngineKind::{Docker, Podman};
use shinytauri_wrapper::container::{
    NEITHER_FOUND, PORT_LIMIT, RunPlan, app_fingerprint, current_platform, dockerfile_label,
    run_args,
};
use shinytauri_wrapper::debug::{self, watch_log};
use shinytauri_wrapper::engine::EngineDiscovery;
use shinytauri_wrapper::instance::InstanceTag;
use shinytauri_wrapper::lines::{last_lines, screen_message};
use shinytauri_wrapper::logfile;
use shinytauri_wrapper::quit::{QuitParts, run_quit};
use shinytauri_wrapper::r_launch::Os;
use shinytauri_wrapper::shell::LIFECYCLE_PAGE;
use shinytauri_wrapper::status::{Phase, Status, StatusLog};
use shinytauri_wrapper::usage::{Row, Sampler, ServerReading, read_server, read_serving};
use tempfile::TempDir;
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio::time::timeout;

use common::backend::{
    Exits, ONE_AT_A_TIME, detail, ends, kill, last_seq, says, statuses, statuses_after,
    wait_for_status, with_phase,
};
use common::engine::FakeEngine;
use common::suite::{Shown, TestWindow, wait_for_shown};
use common::{pid_alive, wait_until};

/// A command's stdout, read lossily.
fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A command's stderr, read lossily.
fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// Whether `text` is a full container ID: 64 lowercase hex characters.
fn is_full_id(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The answer to `GET /` on `127.0.0.1:<port>`, read until the server
/// closes the connection.
fn http_get(port: u16) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to the container");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("a read limit");
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .expect("send the request");
    let mut answer = String::new();
    stream.read_to_string(&mut answer).expect("read the answer");
    answer
}

#[tokio::test]
async fn the_fake_answers_as_docker_and_as_podman() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let engine = FakeEngine::new(json!({}));

    let docker = engine.cli(Docker, &["--version"]);
    let podman = engine.cli(Podman, &["--version"]);

    assert!(docker.status.success(), "{docker:?}");
    assert_eq!(stdout(&docker), "Docker version 29.0.0, build fake\n");
    assert!(podman.status.success(), "{podman:?}");
    assert_eq!(stdout(&podman), "podman version 29.0.0\n");
    let calls = engine.calls();
    let engines: Vec<&Value> = calls.iter().map(|call| &call["engine"]).collect();
    assert_eq!(engines, [&json!("docker"), &json!("podman")], "{calls:#?}");
    for call in &calls {
        assert_eq!(call["args"], json!(["--version"]), "{call}");
        assert!(call["pid"].is_u64(), "{call}");
        let env = call["env"].as_object().expect("the call's env");
        let names: Vec<&String> = env.keys().collect();
        assert_eq!(names, ["CONTAINER_HOST", "DOCKER_HOST", "PATH"], "{call}");
    }
}

#[tokio::test]
async fn the_fake_refuses_a_quoted_template() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let engine = FakeEngine::new(json!({}));

    let out = engine.cli(Docker, &["version", "--format", "'{{json .Server}}'"]);

    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        stderr(&out).contains("error: template holds a quote"),
        "{out:?}"
    );
}

#[tokio::test]
async fn podman_refuses_the_dead_filter() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let engine = FakeEngine::new(json!({}));
    let args = ["ps", "-a", "-q", "--filter", "status=dead"];

    let podman = engine.cli(Podman, &args);
    let docker = engine.cli(Docker, &args);

    assert_eq!(podman.status.code(), Some(125), "{podman:?}");
    assert!(
        stderr(&podman).contains("unknown container state"),
        "{podman:?}"
    );
    assert!(docker.status.success(), "{docker:?}");
}

#[tokio::test]
async fn a_fake_container_runs_serves_and_ends() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let engine = FakeEngine::new(json!({"images": {"img": null}}));

    let run = engine.cli(
        Docker,
        &["run", "-d", "--name", "n", "-p", "127.0.0.1::3838", "img"],
    );
    assert!(run.status.success(), "{run:?}");
    let id = stdout(&run).trim().to_owned();
    assert!(is_full_id(&id), "{run:?}");

    let port = engine.cli(Docker, &["port", &id, "3838/tcp"]);
    assert!(port.status.success(), "{port:?}");
    let host_port: u16 = stdout(&port)
        .trim()
        .strip_prefix("127.0.0.1:")
        .and_then(|port| port.parse().ok())
        .unwrap_or_else(|| panic!("no host port in {port:?}"));
    let answer = http_get(host_port);
    assert!(answer.starts_with("HTTP/1.1 "), "{answer:?}");

    let kill = engine.cli(Docker, &["kill", &id]);
    assert!(kill.status.success(), "{kill:?}");
    let wait = engine.cli(Docker, &["wait", &id]);
    assert!(wait.status.success(), "{wait:?}");
    assert_eq!(stdout(&wait), "137\n");
    let containers = engine.containers();
    assert_eq!(containers.len(), 1, "{containers:#?}");
    assert_eq!(containers[0]["id"], id.as_str());
    assert_eq!(containers[0]["name"], "n");
    assert_eq!(containers[0]["state"], "exited");
    assert_eq!(containers[0]["code"], 137);
}

#[tokio::test]
async fn a_fake_container_outlives_its_run_client() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let engine = FakeEngine::new(json!({"images": {"img": null}, "run": "hang_created"}));

    let mut client = Command::new(engine.program(Docker))
        .args(["run", "-d", "--name", "n", "-p", "127.0.0.1::3838", "img"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the run client");
    let created = wait_until(
        || engine.containers().iter().any(|c| c["name"] == "n"),
        Duration::from_secs(10),
    )
    .await;
    let still_running = client.try_wait().expect("look at the client").is_none();
    client.kill().expect("kill the run client");
    client.wait().expect("reap the run client");

    assert!(created, "{:#?}", engine.containers());
    assert!(still_running, "the run client ended by itself");
    // The daemon has seen the client go once it closed the connection.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let containers = engine.containers();
    assert_eq!(containers.len(), 1, "{containers:#?}");
    assert_eq!(containers[0]["name"], "n");
    assert_eq!(containers[0]["state"], "created");
}

#[tokio::test]
async fn without_a_daemon_server_commands_cannot_connect() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let engine = FakeEngine::without_daemon(json!({}));

    for (kind, args, code) in [
        (Docker, &["info"][..], 1),
        (Podman, &["info"][..], 125),
        (Podman, &["buildx", "version"][..], 125),
    ] {
        let out = engine.cli(kind, args);
        assert_eq!(out.status.code(), Some(code), "{kind:?} {args:?}: {out:?}");
        assert!(
            stderr(&out).contains("Cannot connect"),
            "{kind:?} {args:?}: {out:?}"
        );
    }
    let buildx = engine.cli(Docker, &["buildx", "version"]);
    assert!(buildx.status.success(), "{buildx:?}");
    for kind in [Docker, Podman] {
        let version = engine.cli(kind, &["--version"]);
        assert!(version.status.success(), "{kind:?}: {version:?}");
    }
}

// --- The container backend: finding the engine and the leftover sweep ---

/// The fixture's Dockerfile.
const DOCKERFILE: &[u8] = b"FROM fake\n";

/// How long a test waits for a start to end.
const LIMIT: Duration = Duration::from_secs(30);

/// `finding_runtime`'s message.
const DETECTING: &str = "Detecting container engine...";

/// `context inspect --format {{.Endpoints.docker.Host}}`.
const CONTEXT_INSPECT: [&str; 4] = [
    "context",
    "inspect",
    "--format",
    "{{.Endpoints.docker.Host}}",
];

/// Docker's Windows pipes, in the order they are tried.
#[cfg(windows)]
const PIPES: [&str; 2] = [
    "npipe:////./pipe/docker_engine",
    "npipe:////./pipe/dockerDesktopLinuxEngine",
];

/// A test's folders and its fake engine: `<tmp>/resources` with
/// `app/app.R`, and `dockerfiles/` holding the Dockerfile and
/// `entrypoint.sh`; the wrapper home `<tmp>/home`; the real home
/// `<tmp>/real-home`; and a [`FakeEngine`] with its daemon.
struct Fixture {
    tmp: TempDir,
    engine: FakeEngine,
}

impl Fixture {
    /// The folders, and a fake engine with the settings `cfg`.
    fn new(cfg: Value) -> Fixture {
        let fixture = Fixture {
            tmp: tempfile::tempdir().expect("a temporary folder"),
            engine: FakeEngine::new(cfg),
        };
        let app = fixture.resources().join("app");
        let dockerfiles = fixture.resources().join("dockerfiles");
        for dir in [&app, &dockerfiles, &fixture.home(), &fixture.real_home()] {
            fs::create_dir_all(dir).expect("a fixture folder");
        }
        fs::write(app.join("app.R"), "library(shiny)\n").expect("write app.R");
        fs::write(dockerfiles.join("Dockerfile"), DOCKERFILE).expect("write the Dockerfile");
        fs::write(dockerfiles.join("entrypoint.sh"), "#!/bin/sh\n").expect("write entrypoint.sh");
        fixture
    }

    /// `<tmp>/<name>`.
    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    /// The resources folder, which holds `app/` and `dockerfiles/`.
    fn resources(&self) -> PathBuf {
        self.path("resources")
    }

    /// The wrapper home.
    fn home(&self) -> PathBuf {
        self.path("home")
    }

    /// The real home, which `~` and the sockets under the home name.
    fn real_home(&self) -> PathBuf {
        self.path("real-home")
    }

    /// Docker, the slug `demo-app`, the tag `4.6.2` and a 20 s start-up
    /// limit.
    fn settings(&self) -> ContainerSettings {
        ContainerSettings {
            engine: Some("docker".to_owned()),
            slug: Some("demo-app".to_owned()),
            tag: Some("4.6.2".to_owned()),
            startup_timeout: Duration::from_secs(20),
            ..Default::default()
        }
    }

    /// The fake's folder as the PATH, with no fixed folders, the real home,
    /// no `DOCKER_HOST` and no system sockets.
    fn discovery(&self) -> EngineDiscovery {
        EngineDiscovery {
            os: Os::current(),
            path: Some(self.engine.bin().as_os_str().to_owned()),
            fixed_dirs: false,
            home: self.real_home(),
            docker_host: None,
            system_sockets: Vec::new(),
        }
    }

    /// A backend with `settings` and [`Fixture::discovery`].
    fn backend(&self, settings: ContainerSettings) -> Container {
        self.backend_with(settings, self.discovery())
    }

    /// A backend with `settings` and `discovery`.
    fn backend_with(&self, settings: ContainerSettings, discovery: EngineDiscovery) -> Container {
        Container::new(self.resources(), self.home(), settings, discovery)
    }

    /// The label of an image built from the fixture's Dockerfile.
    fn label(&self) -> String {
        dockerfile_label(DOCKERFILE)
    }

    /// The fake's `images` with the app's own image, current for the
    /// fixture's Dockerfile.
    fn current_image(&self) -> Value {
        json!({"shinytauri/demo-app:4.6.2": {"io.shinytauri.dockerfile": self.label()}})
    }

    /// [`Fixture::settings`] with the configured image `rocker/shiny` and
    /// no tag, so that the image is [`PULLED_IMAGE`].
    fn pull_settings(&self) -> ContainerSettings {
        ContainerSettings {
            image: Some("rocker/shiny".to_owned()),
            tag: None,
            ..self.settings()
        }
    }

    /// The build context, `<resources>/dockerfiles`.
    fn context(&self) -> String {
        self.resources()
            .join("dockerfiles")
            .to_string_lossy()
            .into_owned()
    }

    /// Starts `backend` and, as the app does, pushes the `error` of a start
    /// that failed without pushing one itself.
    async fn start(&self, backend: &Container, log: &Arc<StatusLog>) -> Result<u16, StartError> {
        settled(log, backend.start(Arc::clone(log))).await
    }

    /// [`Fixture::start`] for the app `source`.
    async fn start_app(
        &self,
        backend: &Container,
        log: &Arc<StatusLog>,
        source: AppSource,
    ) -> Result<u16, StartError> {
        settled(log, backend.start_app(Arc::clone(log), source)).await
    }

    /// A folder with nothing in it.
    fn empty_folder(&self) -> PathBuf {
        let empty = self.path("empty");
        fs::create_dir_all(&empty).expect("an empty folder");
        empty
    }

    /// Makes the file `<tmp>/<name>`, as a socket the start finds, and
    /// gives its path.
    fn socket(&self, name: &str) -> PathBuf {
        let socket = self.path(name);
        fs::write(&socket, "").expect("a socket file");
        socket
    }
}

/// The end of `start`, waited for up to [`LIMIT`]; as the app does, the
/// `error` of a start that failed without pushing one itself is pushed.
async fn settled(
    log: &StatusLog,
    start: impl Future<Output = Result<u16, StartError>>,
) -> Result<u16, StartError> {
    let result = timeout(LIMIT, start).await.expect("the start ends");
    if let Err(err) = &result
        && let Some(status) = backend::failure_status(err)
    {
        log.push(status);
    }
    result
}

/// A call's arguments.
fn args(call: &Value) -> Vec<&str> {
    call["args"]
        .as_array()
        .expect("a call's args")
        .iter()
        .map(|arg| arg.as_str().expect("an argument"))
        .collect()
}

/// A call's engine variable or PATH, when set.
fn env_of<'a>(call: &'a Value, name: &str) -> Option<&'a str> {
    call["env"][name].as_str()
}

/// The first folder of a call's PATH.
fn first_path_entry(call: &Value) -> Option<PathBuf> {
    env_of(call, "PATH").and_then(|path| std::env::split_paths(path).next())
}

/// `finding_runtime`, then `error` with `message`.
fn refused(message: &str) -> Vec<Status> {
    vec![
        Status::new(Phase::FindingRuntime, DETECTING),
        Status::new(Phase::Error, message),
    ]
}

/// `finding_runtime`, then `runtime_found` for `engine`.
fn found(engine: &str) -> [Status; 2] {
    [
        Status::new(Phase::FindingRuntime, DETECTING),
        Status::new(Phase::RuntimeFound, format!("Using {engine}")),
    ]
}

/// A container present when the daemon starts, labelled for `app`, whose
/// ID is `c` 64 times.
fn leftover(c: char, state: &str, app: &str) -> Value {
    json!({
        "id": c.to_string().repeat(64),
        "labels": {"io.shinytauri.app": app},
        "state": state,
    })
}

/// The ID `ps -q` prints for the container [`leftover`] made from `c`.
fn short_id(c: char) -> String {
    c.to_string().repeat(12)
}

/// The full IDs of the daemon's containers, sorted.
fn container_ids(engine: &FakeEngine) -> Vec<String> {
    let mut ids: Vec<String> = engine
        .containers()
        .iter()
        .map(|c| c["id"].as_str().expect("a container's ID").to_owned())
        .collect();
    ids.sort();
    ids
}

/// The full IDs of the daemon's containers that no start ran, sorted: a
/// start names its own `shinytauri-<16 hex>`.
fn leftover_ids(engine: &FakeEngine) -> Vec<String> {
    let mut ids: Vec<String> = engine
        .containers()
        .iter()
        .filter(|c| {
            !c["name"]
                .as_str()
                .is_some_and(|n| n.starts_with("shinytauri-"))
        })
        .map(|c| c["id"].as_str().expect("a container's ID").to_owned())
        .collect();
    ids.sort();
    ids
}

/// The IDs that `rm -f` was called with, sorted.
fn removed_ids(engine: &FakeEngine) -> Vec<String> {
    let mut ids: Vec<String> = engine
        .calls_of("rm")
        .into_iter()
        .map(|args| {
            assert_eq!(args.len(), 3, "{args:?}");
            assert_eq!(args[1], "-f", "{args:?}");
            args[2].clone()
        })
        .collect();
    ids.sort();
    ids
}

#[tokio::test]
async fn a_start_finds_docker_and_says_so() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let statuses = statuses(&log).await;
    assert!(statuses.starts_with(&found("Docker")), "{statuses:#?}");
    let calls = fixture.engine.calls();
    let listed: Vec<Vec<&str>> = calls.iter().map(args).collect();
    let first = [
        CONTEXT_INSPECT.to_vec(),
        vec!["version", "--format", "{{json .Server}}"],
        vec![
            "ps",
            "-a",
            "-q",
            "--filter",
            "label=io.shinytauri.app=demo-app",
            "--filter",
            "status=exited",
            "--filter",
            "status=dead",
        ],
    ];
    assert!(listed.starts_with(&first), "{calls:#?}");
    assert!(
        !listed.iter().any(|args| args.contains(&"--version")),
        "{calls:#?}"
    );
    for call in &calls[1..] {
        assert_eq!(
            env_of(call, "DOCKER_HOST"),
            Some("unix:///fake/docker.sock"),
            "{call}"
        );
        assert_eq!(
            first_path_entry(call).as_deref(),
            Some(fixture.engine.bin()),
            "{call}"
        );
    }
}

/// With no engine set, `docker --version`, then `podman --version`.
#[tokio::test]
async fn an_unset_engine_tries_docker_then_podman() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"version_fails": ["docker"]}));
    let settings = ContainerSettings {
        engine: None,
        ..fixture.settings()
    };
    let backend = fixture.backend(settings);
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let calls = fixture.engine.calls();
    let first: Vec<(&str, Vec<&str>)> = calls
        .iter()
        .take(2)
        .map(|call| (call["engine"].as_str().expect("an engine"), args(call)))
        .collect();
    assert_eq!(
        first,
        [("docker", vec!["--version"]), ("podman", vec!["--version"])],
        "{calls:#?}"
    );
    let statuses = statuses(&log).await;
    assert!(statuses.starts_with(&found("Podman")), "{statuses:#?}");
}

#[tokio::test]
async fn neither_engine_found() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({}));
    let discovery = EngineDiscovery {
        path: Some(fixture.empty_folder().into_os_string()),
        ..fixture.discovery()
    };
    let settings = ContainerSettings {
        engine: None,
        ..fixture.settings()
    };
    let backend = fixture.backend_with(settings, discovery);
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    assert_eq!(statuses(&log).await, refused(NEITHER_FOUND));
    assert_eq!(fixture.engine.calls(), Vec::<Value>::new());
}

#[tokio::test]
async fn a_set_engine_that_is_missing() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({}));
    let discovery = EngineDiscovery {
        path: Some(fixture.empty_folder().into_os_string()),
        ..fixture.discovery()
    };
    let rows = [
        (
            "docker",
            "Docker was not found.\n\nInstall Docker: https://docs.docker.com/get-docker/",
        ),
        (
            "podman",
            "Podman was not found.\n\nInstall Podman: https://podman.io/getting-started/installation",
        ),
    ];

    for (engine, text) in rows {
        let settings = ContainerSettings {
            engine: Some(engine.to_owned()),
            ..fixture.settings()
        };
        let backend = fixture.backend_with(settings, discovery.clone());
        let log = StatusLog::new();
        let _ = fixture.start(&backend, &log).await;
        assert_eq!(statuses(&log).await, refused(text), "{engine}");
    }
    assert_eq!(fixture.engine.calls(), Vec::<Value>::new());
}

/// Settings the wrapper refuses end the start before any engine
/// command.
#[tokio::test]
async fn refused_settings_run_no_engine_command() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({}));
    let base = fixture.settings();
    let rows = [
        (
            ContainerSettings {
                engine: Some("lxc".to_owned()),
                ..base.clone()
            },
            "Unknown container engine lxc: use docker or podman.",
        ),
        (
            ContainerSettings {
                image: Some("-x".to_owned()),
                ..base.clone()
            },
            "Invalid container image -x.",
        ),
        (
            ContainerSettings {
                tag: Some("-t".to_owned()),
                ..base.clone()
            },
            "Invalid container tag -t.",
        ),
        (
            ContainerSettings {
                slug: Some("Bad_Slug".to_owned()),
                ..base.clone()
            },
            "App slug Bad_Slug cannot name a container image.",
        ),
        (
            ContainerSettings {
                env: vec![("PORT".to_owned(), json!("1"))],
                ..base.clone()
            },
            "Container env PORT is set by shinytauri and cannot be changed.",
        ),
    ];

    for (settings, text) in rows {
        let backend = fixture.backend(settings);
        let log = StatusLog::new();
        let _ = fixture.start(&backend, &log).await;
        assert_eq!(statuses(&log).await, refused(text), "{text}");
        assert_eq!(fixture.engine.calls(), Vec::<Value>::new(), "{text}");
    }
}

/// The volumes are checked once the engine's host is found, before the
/// probe.
#[tokio::test]
async fn a_refused_volume_ends_after_the_host_is_found() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({}));
    let host = if cfg!(windows) {
        "C:\\Windows\\Temp"
    } else {
        "/etc"
    };
    let settings = ContainerSettings {
        volumes: vec![(host.to_owned(), json!("/data"))],
        ..fixture.settings()
    };
    let backend = fixture.backend(settings);
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let text = format!("Refusing to mount {host} into the container: it is a system folder.");
    assert_eq!(statuses(&log).await, refused(&text));
    let calls = fixture.engine.calls();
    let listed: Vec<Vec<&str>> = calls.iter().map(args).collect();
    assert_eq!(listed, [CONTEXT_INSPECT.to_vec()], "{calls:#?}");
}

/// No context, no pipe that answers and no socket file.
#[tokio::test]
async fn no_host_means_cannot_connect() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"context_fails": true, "info_fails": true}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    assert_eq!(statuses(&log).await, refused(Docker.cannot_connect()));
}

/// A socket file that exists is the host when the context names none.
#[cfg(unix)]
#[tokio::test]
async fn a_socket_file_is_found_when_the_context_fails() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"context_fails": true}));
    let url = format!("unix://{}", fixture.socket("d.sock").display());
    let discovery = EngineDiscovery {
        system_sockets: vec![url.clone()],
        ..fixture.discovery()
    };
    let backend = fixture.backend_with(fixture.settings(), discovery);
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let statuses = statuses(&log).await;
    assert!(statuses.starts_with(&found("Docker")), "{statuses:#?}");
    let calls = fixture.engine.calls();
    assert_eq!(args(&calls[0]), CONTEXT_INSPECT, "{calls:#?}");
    assert!(calls.len() > 1, "{calls:#?}");
    for call in &calls[1..] {
        assert_eq!(env_of(call, "DOCKER_HOST"), Some(url.as_str()), "{call}");
    }
}

/// On Windows, the first pipe that answers `info` is the host when the
/// context names none.
#[cfg(windows)]
#[tokio::test]
async fn a_pipe_is_found_when_the_context_fails() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"context_fails": true}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let calls = fixture.engine.calls();
    assert_eq!(args(&calls[1]), ["-H", PIPES[0], "info"], "{calls:#?}");
    let statuses = statuses(&log).await;
    assert!(statuses.starts_with(&found("Docker")), "{statuses:#?}");
    assert!(calls.len() > 2, "{calls:#?}");
    for call in &calls[2..] {
        assert_eq!(env_of(call, "DOCKER_HOST"), Some(PIPES[0]), "{call}");
    }
}

/// A Podman machine's socket that exists is the host, and it is probed
/// with `info`.
#[tokio::test]
async fn podman_uses_its_machine_socket() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({}));
    let socket = fixture.socket("p.sock");
    fixture
        .engine
        .set(json!({"machine_socket": socket.to_string_lossy()}));
    let settings = ContainerSettings {
        engine: Some("podman".to_owned()),
        ..fixture.settings()
    };
    let backend = fixture.backend(settings);
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let calls = fixture.engine.calls();
    let listed: Vec<Vec<&str>> = calls.iter().map(args).collect();
    let first = [
        vec![
            "machine",
            "inspect",
            "--format",
            "{{.ConnectionInfo.PodmanSocket.Path}}",
        ],
        vec!["info"],
    ];
    assert!(listed.starts_with(&first), "{calls:#?}");
    let url = format!("unix://{}", socket.display());
    for call in &calls[1..] {
        assert_eq!(env_of(call, "CONTAINER_HOST"), Some(url.as_str()), "{call}");
    }
    let statuses = statuses(&log).await;
    assert!(statuses.starts_with(&found("Podman")), "{statuses:#?}");
}

/// A machine socket that does not exist is passed over for the default
/// connection.
#[tokio::test]
async fn podman_ignores_a_machine_socket_that_does_not_exist() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({}));
    let missing = fixture.path("none.sock");
    fixture
        .engine
        .set(json!({"machine_socket": missing.to_string_lossy()}));
    let settings = ContainerSettings {
        engine: Some("podman".to_owned()),
        ..fixture.settings()
    };
    let backend = fixture.backend(settings);
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let calls = fixture.engine.calls();
    let listed: Vec<Vec<&str>> = calls.iter().map(args).collect();
    assert!(listed.len() >= 2, "{calls:#?}");
    assert_eq!(listed[0][..2], ["machine", "inspect"], "{calls:#?}");
    assert_eq!(listed[1], ["info"], "{calls:#?}");
    for call in &calls {
        assert_eq!(env_of(call, "CONTAINER_HOST"), None, "{call}");
    }
    let statuses = statuses(&log).await;
    assert!(statuses.starts_with(&found("Podman")), "{statuses:#?}");
}

/// A context that names no host falls through to the sockets.
#[cfg(unix)]
#[tokio::test]
async fn an_empty_context_falls_through_to_the_sockets() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"context_host": ""}));
    let url = format!("unix://{}", fixture.socket("d.sock").display());
    let discovery = EngineDiscovery {
        system_sockets: vec![url.clone()],
        ..fixture.discovery()
    };
    let backend = fixture.backend_with(fixture.settings(), discovery);
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let statuses = statuses(&log).await;
    assert!(statuses.starts_with(&found("Docker")), "{statuses:#?}");
    let calls = fixture.engine.calls();
    assert!(calls.len() > 1, "{calls:#?}");
    for call in &calls[1..] {
        assert_eq!(env_of(call, "DOCKER_HOST"), Some(url.as_str()), "{call}");
    }
}

/// The first socket file that exists wins.
#[cfg(unix)]
#[tokio::test]
async fn the_first_existing_socket_wins() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"context_fails": true}));
    let missing = format!("unix://{}", fixture.path("a.sock").display());
    let present = format!("unix://{}", fixture.socket("b.sock").display());
    let discovery = EngineDiscovery {
        system_sockets: vec![missing, present.clone()],
        ..fixture.discovery()
    };
    let backend = fixture.backend_with(fixture.settings(), discovery);
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let calls = fixture.engine.calls();
    assert!(calls.len() > 1, "{calls:#?}");
    for call in &calls[1..] {
        assert_eq!(
            env_of(call, "DOCKER_HOST"),
            Some(present.as_str()),
            "{call}"
        );
    }
}

/// The second pipe is tried when the first does not answer.
#[cfg(windows)]
#[tokio::test]
async fn the_second_pipe_is_tried() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"context_fails": true, "info_fails_for": [PIPES[0]]}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let calls = fixture.engine.calls();
    let listed: Vec<Vec<&str>> = calls.iter().map(args).collect();
    assert!(listed.len() > 3, "{calls:#?}");
    assert_eq!(listed[1], ["-H", PIPES[0], "info"], "{calls:#?}");
    assert_eq!(listed[2], ["-H", PIPES[1], "info"], "{calls:#?}");
    for call in &calls[3..] {
        assert_eq!(env_of(call, "DOCKER_HOST"), Some(PIPES[1]), "{call}");
    }
}

/// Podman's default connection answered the `info`, so no second one runs, and
/// no call names a host.
#[tokio::test]
async fn podman_uses_its_default_connection() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"machine_socket": ""}));
    let settings = ContainerSettings {
        engine: Some("podman".to_owned()),
        ..fixture.settings()
    };
    let backend = fixture.backend(settings);
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let calls = fixture.engine.calls();
    assert_eq!(fixture.engine.calls_of("info"), [["info"]], "{calls:#?}");
    for call in &calls {
        assert_eq!(env_of(call, "CONTAINER_HOST"), None, "{call}");
    }
    let statuses = statuses(&log).await;
    assert!(statuses.starts_with(&found("Podman")), "{statuses:#?}");
}

#[tokio::test]
async fn podman_with_no_connection_cannot_connect() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"info_fails": true}));
    let settings = ContainerSettings {
        engine: Some("podman".to_owned()),
        ..fixture.settings()
    };
    let backend = fixture.backend(settings);
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    assert_eq!(statuses(&log).await, refused(Podman.cannot_connect()));
}

/// `context inspect` names a host while the daemon is down, and the
/// probe says so before `runtime_found`.
#[tokio::test]
async fn a_stopped_daemon_is_reported_before_runtime_found() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"daemon_down": true}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let statuses = statuses(&log).await;
    assert_eq!(statuses.len(), 2, "{statuses:#?}");
    assert_eq!(
        statuses[0],
        Status::new(Phase::FindingRuntime, DETECTING),
        "{statuses:#?}"
    );
    assert_eq!(statuses[1].phase, Phase::Error, "{statuses:#?}");
    assert_eq!(
        statuses[1].message.as_deref(),
        Some(Docker.cannot_connect()),
        "{statuses:#?}"
    );
    let stderr = detail(&statuses[1])["stderr"]
        .as_str()
        .expect("the probe's stderr");
    assert!(stderr.contains("Cannot connect"), "{stderr:?}");
}

/// A daemon that runs Windows containers cannot run the app.
#[tokio::test]
async fn windows_containers_are_refused() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"os": "windows"}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    assert_eq!(
        statuses(&log).await,
        refused(
            "Docker is running Windows containers, and this app needs Linux containers.\n\n\
             Switch Docker Desktop to Linux containers and try again."
        )
    );
}

/// The engine's own status filter picks the leftovers: this app's
/// exited and dead containers, never a running or created one, nor another
/// app's.
#[tokio::test]
async fn leftovers_are_removed_with_the_engines_own_filter() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"containers": [
        leftover('a', "exited", "demo-app"),
        leftover('b', "dead", "demo-app"),
        leftover('c', "running", "demo-app"),
        leftover('d', "created", "demo-app"),
        leftover('e', "exited", "other"),
    ]}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    assert_eq!(
        removed_ids(&fixture.engine),
        [short_id('a'), short_id('b')],
        "{:#?}",
        fixture.engine.calls()
    );
    let kept: Vec<String> = ['c', 'd', 'e']
        .into_iter()
        .map(|c| c.to_string().repeat(64))
        .collect();
    assert_eq!(leftover_ids(&fixture.engine), kept);
}

/// Podman knows no `dead` state, so its listing leaves the filter out.
#[tokio::test]
async fn podman_leftovers_skip_the_dead_filter() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({
        "machine_socket": "",
        "containers": [
            leftover('a', "exited", "demo-app"),
            leftover('b', "dead", "demo-app"),
            leftover('c', "running", "demo-app"),
            leftover('d', "created", "demo-app"),
            leftover('e', "exited", "other"),
        ],
    }));
    let settings = ContainerSettings {
        engine: Some("podman".to_owned()),
        ..fixture.settings()
    };
    let backend = fixture.backend(settings);
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let listings = fixture.engine.calls_of("ps");
    assert_eq!(
        listings,
        [[
            "ps",
            "-a",
            "-q",
            "--filter",
            "label=io.shinytauri.app=demo-app",
            "--filter",
            "status=exited",
        ]],
        "{listings:#?}"
    );
    assert_eq!(removed_ids(&fixture.engine), [short_id('a')]);
    let kept: Vec<String> = ['b', 'c', 'd', 'e']
        .into_iter()
        .map(|c| c.to_string().repeat(64))
        .collect();
    assert_eq!(leftover_ids(&fixture.engine), kept);
}

/// A leftover that cannot be removed is logged, and the start goes on to the
/// image step.
#[tokio::test]
async fn a_failed_leftover_removal_lets_the_start_go_on() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({
        "rm": "fail",
        "containers": [leftover('a', "exited", "demo-app")],
    }));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert_eq!(removed_ids(&fixture.engine), [short_id('a')]);
    let calls = fixture.engine.calls();
    let listed: Vec<Vec<&str>> = calls.iter().map(args).collect();
    let rm = listed
        .iter()
        .position(|args| args.first() == Some(&"rm"))
        .expect("the leftover's rm");
    assert_eq!(
        listed.get(rm + 1).and_then(|args| args.get(..2)),
        Some(&["image", "inspect"][..]),
        "{calls:#?}"
    );
    let statuses = statuses(&log).await;
    assert!(statuses.starts_with(&found("Docker")), "{statuses:#?}");
    for status in &statuses {
        let text = serde_json::to_string(status)
            .expect("a status as JSON")
            .to_lowercase();
        assert!(!text.contains(&short_id('a')), "{status:?}");
        assert!(!text.contains("leftover"), "{status:?}");
    }
    // The sweep's failure ends nothing: the start never reports an error of
    // its own here.
    assert_ne!(result, Err(StartError::Reported), "{statuses:#?}");
}

// --- The container backend: this instance's leftovers ---

/// The instance key the tests give a backend.
const KEY: &str = "d29fd43165f00272";

/// The filter of the instance sweep's listing.
const INSTANCE_FILTER: &str = "label=io.shinytauri.instance=d29fd43165f00272";

/// [`leftover`] for the app `demo-app`, labelled for the instance `key`
/// when one is given.
fn instance_leftover(c: char, state: &str, key: Option<&str>) -> Value {
    let mut container = leftover(c, state, "demo-app");
    if let Some(key) = key {
        container["labels"]["io.shinytauri.instance"] = json!(key);
    }
    container
}

/// The fake's settings with this instance's containers in each state
/// (`a` to `d`), another instance's running one (`e`), and an exited one
/// with no instance label (`f`).
fn instance_leftovers() -> Value {
    json!({"containers": [
        instance_leftover('a', "running", Some(KEY)),
        instance_leftover('b', "created", Some(KEY)),
        instance_leftover('c', "exited", Some(KEY)),
        instance_leftover('d', "dead", Some(KEY)),
        instance_leftover('e', "running", Some("0123456789abcdef")),
        instance_leftover('f', "exited", None),
    ]})
}

/// A backend with [`Fixture::settings`] for the instance [`KEY`], which
/// holds the single-instance lock or not.
fn instance_backend(fixture: &Fixture, locked: bool) -> Container {
    let tag = InstanceTag {
        key: KEY.to_owned(),
        locked,
    };
    fixture.backend(fixture.settings()).with_instance(Some(tag))
}

/// The `ps` calls that list this instance's containers.
fn instance_listings(engine: &FakeEngine) -> Vec<Vec<String>> {
    engine
        .calls_of("ps")
        .into_iter()
        .filter(|args| args.iter().any(|arg| arg == INSTANCE_FILTER))
        .collect()
}

/// The `ps` IDs of the leftovers made from `chars`.
fn short_ids(chars: &[char]) -> Vec<String> {
    chars.iter().copied().map(short_id).collect()
}

/// The full IDs of the leftovers made from `chars`.
fn full_ids(chars: &[char]) -> Vec<String> {
    chars.iter().map(|c| c.to_string().repeat(64)).collect()
}

/// Under the lock, the first start removes every container of this instance
/// with `rm -f`, whatever its state, before the sweep. The listing runs once
/// per backend, so a later start keeps the containers this run started.
/// Another instance's container stays, and the one with no instance label goes
/// only because the sweep takes this app's exited containers.
#[tokio::test]
async fn under_the_lock_every_container_of_this_instance_goes() {
    let _serial = ONE_AT_A_TIME.lock().await;
    debug::set_quiet_stderr(true);
    let fixture = with_current_image(instance_leftovers());
    let backend = instance_backend(&fixture, true);
    let log = StatusLog::new();

    let first = fixture.start(&backend, &log).await;
    backend.stop(&log).await;
    let second = fixture.start(&backend, &log).await;

    assert!(
        first.is_ok() && second.is_ok(),
        "{:#?}",
        statuses(&log).await
    );
    assert_eq!(
        instance_listings(&fixture.engine),
        [["ps", "-a", "-q", "--filter", INSTANCE_FILTER]]
    );
    let leftovers = short_ids(&['a', 'b', 'c', 'd', 'e', 'f']);
    let removed: Vec<String> = removed_ids(&fixture.engine)
        .into_iter()
        .filter(|id| leftovers.contains(id))
        .collect();
    assert_eq!(removed, short_ids(&['a', 'b', 'c', 'd', 'f']));
    assert_eq!(leftover_ids(&fixture.engine), full_ids(&['e']));
    // The instance's listing is the first `ps`, before the leftover sweep's.
    let listings = fixture.engine.calls_of("ps");
    assert_eq!(listings[0][4], INSTANCE_FILTER, "{listings:#?}");
    // The second start's container is this run's, and no sweep took it.
    let own = backend
        .container_id()
        .expect("the second start's container");
    assert!(
        !removed_ids(&fixture.engine).contains(&own),
        "{:#?}",
        fixture.engine.calls()
    );
}

/// Without the lock, another copy of the app may be running, so this
/// instance's running and created containers stay and no instance listing
/// runs; the sweep still takes this app's exited and dead ones.
#[tokio::test]
async fn without_the_lock_only_exited_and_dead_go() {
    let _serial = ONE_AT_A_TIME.lock().await;
    debug::set_quiet_stderr(true);
    let fixture = with_current_image(instance_leftovers());
    let backend = instance_backend(&fixture, false);
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert!(result.is_ok(), "{:#?}", statuses(&log).await);
    assert_eq!(
        instance_listings(&fixture.engine),
        Vec::<Vec<String>>::new()
    );
    assert_eq!(removed_ids(&fixture.engine), short_ids(&['c', 'd', 'f']));
    assert_eq!(leftover_ids(&fixture.engine), full_ids(&['a', 'b', 'e']));
}

/// `run` labels the container with the instance key, right after
/// the app's label, whether or not the run holds the lock, so that a later
/// run under the lock finds it.
#[tokio::test]
async fn a_started_container_carries_the_instance_label() {
    let _serial = ONE_AT_A_TIME.lock().await;
    debug::set_quiet_stderr(true);
    for locked in [true, false] {
        let fixture = with_current_image(json!({}));
        let backend = instance_backend(&fixture, locked);
        let log = StatusLog::new();

        let result = fixture.start(&backend, &log).await;

        assert!(result.is_ok(), "{:#?}", statuses(&log).await);
        let run = the_run(&fixture.engine);
        let labels = [
            "--label",
            "io.shinytauri.app=demo-app",
            "--label",
            "io.shinytauri.instance=d29fd43165f00272",
        ];
        assert!(run.windows(4).any(|w| w == labels), "{locked} {run:?}");
        let containers = fixture.engine.containers();
        assert_eq!(
            containers[0]["labels"]["io.shinytauri.instance"], KEY,
            "{containers:#?}"
        );
    }
}

/// Podman's `rm -f` of a running container first waits out the container's 10
/// s stop timeout, and R runs as PID 1 with no SIGTERM handler, so the
/// instance sweep's `rm -f` runs under `limits.remove`, not `limits.leftover`,
/// which the sweep of ended containers keeps. Here the fake's `rm` takes 2 s,
/// past a 1 s `leftover` limit and within a 10 s `remove` one: this instance's
/// running leftover (`9`) is removed, and the exited one with no instance
/// label (`8`) times out.
#[tokio::test]
async fn the_instance_sweep_waits_for_a_slow_removal() {
    let _serial = ONE_AT_A_TIME.lock().await;
    debug::set_quiet_stderr(true);
    let fixture = with_current_image(json!({
        "machine_socket": "",
        "rm_ms": 2000,
        "containers": [
            instance_leftover('9', "running", Some(KEY)),
            instance_leftover('8', "exited", None),
        ],
    }));
    let settings = ContainerSettings {
        engine: Some("podman".to_owned()),
        ..fixture.settings()
    };
    let limits = ContainerLimits {
        leftover: Duration::from_secs(1),
        remove: Duration::from_secs(10),
        ..ContainerLimits::default()
    };
    let tag = InstanceTag {
        key: KEY.to_owned(),
        locked: true,
    };
    let backend = fixture
        .backend(settings)
        .with_limits(limits)
        .with_instance(Some(tag));
    let log = StatusLog::new();
    let watch = watch_log();

    let result = fixture.start(&backend, &log).await;

    assert!(result.is_ok(), "{:#?}", statuses(&log).await);
    assert_eq!(removed_ids(&fixture.engine), short_ids(&['8', '9']));
    let lines = watch.lines();
    let removed = "INFO Removed leftover container 999999999999".to_owned();
    assert!(lines.contains(&removed), "{lines:#?}");
    let not_removed = "WARN Could not remove leftover container 999999999999";
    assert!(
        !lines.iter().any(|line| line.starts_with(not_removed)),
        "{lines:#?}"
    );
    let timed_out =
        "WARN Could not remove leftover container 888888888888: no answer within 1 second";
    assert!(lines.contains(&timed_out.to_owned()), "{lines:#?}");
}

// --- The container backend: the image ---

/// The app's own image in [`Fixture::settings`].
const OWN_IMAGE: &str = "shinytauri/demo-app:4.6.2";

/// The image of [`Fixture::pull_settings`].
const PULLED_IMAGE: &str = "rocker/shiny:latest";

/// The opening status of a build.
const BUILDING: &str = "Building container image (first launch)...";

/// The opening status of a pull of [`PULLED_IMAGE`].
const PULLING: &str = "Pulling image rocker/shiny:latest...";

/// The error for the app's own image with no Dockerfile.
const NO_DOCKERFILE: &str = "The container image could not be found, and the app has no \
     Dockerfile to build it from.\n\nImage: shinytauri/demo-app:4.6.2\n\nEither:\n- Set \
     container.image in _shinytauri.yml to a registry image\n- Rebuild the app with the \
     container strategy to embed the Dockerfile";

/// The `error` for an image failure whose whole text is `text`: the screen
/// shows `screen_message(text)`, and Show details all of it.
fn image_error(text: &str) -> Status {
    Status::new(Phase::Error, screen_message(text)).with_detail(json!({"stderr": text}))
}

/// The text for a failed pull of `image`, `error` after `Error: `.
fn pull_error(image: &str, error: &str) -> String {
    format!(
        "The container image could not be pulled.\n\nImage: {image}\nPlatform: {}\nError: \
         {error}",
        current_platform()
    )
}

/// The text for a failed build of [`OWN_IMAGE`] on the engine `title` whose
/// output was `lines`.
fn build_error(title: &str, lines: &[String]) -> String {
    let output = if lines.is_empty() {
        String::new()
    } else {
        format!(
            "Last lines of the build's output:\n{}\n\n",
            lines.join("\n")
        )
    };
    format!(
        "The container image could not be built.\n\nImage: {OWN_IMAGE}\n\n{output}Ensure \
         {title} is running and has internet access for pulling base images."
    )
}

/// What the screen says once a build of one step has begun it.
const ONE_STEP: &str = "Building container image, step 1 of 1...";

/// `downloading_runtime` with `message` and `percent: -1`, as a pull or a
/// build opens.
fn opening(message: &str) -> Status {
    Status::new(Phase::DownloadingRuntime, message).with_percent(-1)
}

/// `image inspect --format {{json .Config.Labels}} <image>`.
fn label_inspect(image: &str) -> Vec<String> {
    [
        "image",
        "inspect",
        "--format",
        "{{json .Config.Labels}}",
        image,
    ]
    .map(str::to_owned)
    .to_vec()
}

/// `image inspect <image>`.
fn image_inspect(image: &str) -> Vec<String> {
    ["image", "inspect", image].map(str::to_owned).to_vec()
}

/// `pull --platform <P> <image>`.
fn pull_call(image: &str) -> Vec<String> {
    ["pull", "--platform", current_platform(), image]
        .map(str::to_owned)
        .to_vec()
}

/// The build of the app's own image with `label` from the fixture's
/// context: `buildx build` when `buildx`, else `build`.
fn build_call(fixture: &Fixture, buildx: bool, label: &str) -> Vec<String> {
    let platform = current_platform();
    let command: &[&str] = if buildx {
        &["buildx", "build", "--platform", platform, "--load"]
    } else {
        &["build", "--platform", platform]
    };
    let label = format!("io.shinytauri.dockerfile={label}");
    let context = fixture.context();
    let rest = [
        "--pull",
        "--progress=plain",
        "--label",
        &label,
        "-t",
        OWN_IMAGE,
        &context,
    ];
    command
        .iter()
        .chain(&rest)
        .map(|arg| (*arg).to_owned())
        .collect()
}

/// Whether `args` start a build: `build` or `buildx build`.
fn is_build(args: &[String]) -> bool {
    args.first().is_some_and(|first| first == "build")
        || args.get(..2).is_some_and(|two| two == ["buildx", "build"])
}

/// Every build call, in order.
fn builds(engine: &FakeEngine) -> Vec<Vec<String>> {
    calls_as_strings(engine)
        .into_iter()
        .filter(|args| is_build(args))
        .collect()
}

/// Every call's arguments, in order.
fn calls_as_strings(engine: &FakeEngine) -> Vec<Vec<String>> {
    engine
        .calls()
        .iter()
        .map(|call| args(call).into_iter().map(str::to_owned).collect())
        .collect()
}

/// The pid of the first client whose arguments `which` picks, once its call
/// is in the log.
async fn client_pid(engine: &FakeEngine, which: impl Fn(&[String]) -> bool) -> u32 {
    let mut pid = None;
    let logged = wait_until(
        || {
            pid = engine.calls().iter().find_map(|call| {
                let args: Vec<String> = args(call).into_iter().map(str::to_owned).collect();
                which(&args)
                    .then(|| call["pid"].as_u64())
                    .flatten()
                    .and_then(|pid| u32::try_from(pid).ok())
            });
            pid.is_some()
        },
        LIMIT,
    )
    .await;
    assert!(logged, "no such call in {:#?}", engine.calls());
    pid.expect("the client's pid")
}

/// Whether the start pushed no `error` of its own: the log's only `error`,
/// if any, is the one [`Fixture::start`] adds for a `Failed` result.
fn no_error_of_its_own(statuses: &[Status], result: &Result<u16, StartError>) -> bool {
    let added = result.as_ref().err().and_then(backend::failure_status);
    result != &Err(StartError::Reported)
        && statuses
            .iter()
            .filter(|status| status.phase == Phase::Error)
            .all(|status| Some(status) == added.as_ref())
}

/// The last status, which must be `error` with `message`; gives its
/// `detail.stderr`.
fn ends_with_error(statuses: &[Status], message: &str) -> String {
    let last = statuses.last().expect("a status");
    assert_eq!(last.phase, Phase::Error, "{statuses:#?}");
    assert_eq!(last.message.as_deref(), Some(message), "{statuses:#?}");
    detail(last)["stderr"]
        .as_str()
        .expect("the output in detail.stderr")
        .to_owned()
}

/// An image whose label matches the Dockerfile is used as it is.
#[tokio::test]
async fn an_image_with_the_current_label_is_reused() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({}));
    fixture
        .engine
        .set(json!({"images": fixture.current_image()}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let calls = fixture.engine.calls();
    assert_eq!(
        fixture.engine.calls_of("image"),
        [label_inspect(OWN_IMAGE)],
        "{calls:#?}"
    );
    assert_eq!(fixture.engine.calls_of("buildx"), Vec::<Vec<String>>::new());
    assert_eq!(builds(&fixture.engine), Vec::<Vec<String>>::new());
    assert_eq!(fixture.engine.calls_of("pull"), Vec::<Vec<String>>::new());
    assert_eq!(
        with_phase(&log, Phase::DownloadingRuntime).await,
        Vec::<Status>::new()
    );
}

/// No image, no labels, no label or another label means a build,
/// which opens as a rebuild only for an image with another label.
#[tokio::test]
async fn a_missing_or_stale_label_builds() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let rows = [
        (json!({}), BUILDING),
        (json!({OWN_IMAGE: null}), BUILDING),
        (json!({OWN_IMAGE: {}}), BUILDING),
        (old_image(), REBUILDING),
    ];

    for (images, opens) in rows {
        let fixture = Fixture::new(json!({"images": images}));
        let backend = fixture.backend(fixture.settings());
        let log = StatusLog::new();

        let _ = fixture.start(&backend, &log).await;

        let statuses = statuses(&log).await;
        let mut opened = found("Docker").to_vec();
        opened.push(opening(opens));
        assert!(statuses.starts_with(&opened), "{images}: {statuses:#?}");
        let listed = calls_as_strings(&fixture.engine);
        let buildx = listed
            .iter()
            .position(|args| args == &["buildx", "version"])
            .unwrap_or_else(|| panic!("{images}: no buildx version in {listed:#?}"));
        assert_eq!(
            listed.get(buildx + 1),
            Some(&build_call(&fixture, true, &fixture.label())),
            "{images}: {listed:#?}"
        );
        assert_eq!(builds(&fixture.engine).len(), 1, "{images}: {listed:#?}");
    }
}

/// Without `buildx`, the engine's own `build` runs.
#[tokio::test]
async fn without_buildx_the_plain_build_runs() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"buildx": false}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    assert_eq!(
        builds(&fixture.engine),
        [build_call(&fixture, false, &fixture.label())],
        "{:#?}",
        fixture.engine.calls()
    );
}

/// The label follows the Dockerfile, so an edited one builds again.
#[tokio::test]
async fn an_edited_dockerfile_rebuilds() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let edited: &[u8] = b"FROM fake2\n";

    let _ = fixture.start(&backend, &log).await;
    let first = builds(&fixture.engine).len();
    backend.stop(&log).await;
    let _ = fixture.start(&backend, &log).await;
    let second = builds(&fixture.engine).len() - first;
    backend.stop(&log).await;
    let dockerfile = fixture.resources().join("dockerfiles").join("Dockerfile");
    fs::write(dockerfile, edited).expect("edit the Dockerfile");
    let _ = fixture.start(&backend, &log).await;
    let all = builds(&fixture.engine);

    assert_eq!(
        [first, second, all.len() - first - second],
        [1, 0, 1],
        "{all:#?}"
    );
    assert_eq!(
        all.last(),
        Some(&build_call(&fixture, true, &dockerfile_label(edited)))
    );
}

/// Build steps become `downloading_runtime` statuses with no
/// `percent`, at most one per 250 ms, and the last line is shown.
#[tokio::test]
async fn build_lines_become_throttled_statuses() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"build_line_count": 2000}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let began = Instant::now();
    let _ = fixture.start(&backend, &log).await;
    let elapsed_ms = began.elapsed().as_millis();

    let statuses = statuses(&log).await;
    let opened = statuses
        .iter()
        .position(|status| status == &opening(BUILDING))
        .unwrap_or_else(|| panic!("no opening status in {statuses:#?}"));
    let lines: Vec<&Status> = statuses[opened + 1..]
        .iter()
        .filter(|status| status.phase == Phase::DownloadingRuntime)
        .collect();
    assert!(
        lines.iter().all(|status| status.percent.is_none()),
        "{lines:#?}"
    );
    assert!(
        lines.len() as u128 <= elapsed_ms / 250 + 2,
        "{} statuses in {elapsed_ms} ms: {lines:#?}",
        lines.len()
    );
    assert_eq!(
        lines.last().and_then(|status| status.message.as_deref()),
        Some("Building container image, step 2000 of 2000..."),
        "{lines:#?}"
    );
    if let Some(starting) = statuses
        .iter()
        .position(|status| status.phase == Phase::StartingServer)
    {
        assert!(
            statuses[starting..]
                .iter()
                .all(|status| status.phase != Phase::DownloadingRuntime),
            "{statuses:#?}"
        );
    }
}

/// A build message's status holds its first 100 characters, and a line that
/// says nothing to a person does not replace it.
#[tokio::test]
async fn a_long_build_line_is_cut_to_100_characters() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let line = format!("#7 1.2 Collecting {}", "x".repeat(300));
    let fixture = Fixture::new(json!({"build_lines": [line, "#7 DONE 9.9s"]}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let shown: Vec<Status> = with_phase(&log, Phase::DownloadingRuntime)
        .await
        .into_iter()
        .skip_while(|status| status != &opening(BUILDING))
        .skip(1)
        .collect();
    assert_eq!(
        shown,
        [Status::new(
            Phase::DownloadingRuntime,
            format!("Installing {}", "x".repeat(89))
        )]
    );
}

/// A failed build says so in plain words, then
/// shows the last 15 lines of its text, the hint that names the engine
/// last; Show details holds the build's whole output. No container is run.
#[tokio::test]
async fn a_failed_build_names_its_last_lines() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let lines: Vec<String> = (1..=40).map(|n| format!("build line {n}")).collect();
    for (engine, title) in [("docker", "Docker"), ("podman", "Podman")] {
        let fixture = Fixture::new(json!({
            "build": "fail",
            "build_lines": lines,
            "machine_socket": "",
        }));
        let settings = ContainerSettings {
            engine: Some(engine.to_owned()),
            ..fixture.settings()
        };
        let backend = fixture.backend(settings);
        let log = StatusLog::new();

        let result = fixture.start(&backend, &log).await;

        let shown = format!(
            "The container image could not be built.\n\n{}\nEnsure {title} is running and has \
             internet access for pulling base images.",
            lines[26..].join("\n")
        );
        let text = build_error(title, &lines);
        let statuses = statuses(&log).await;
        let last = statuses.last().expect("a status");
        assert_eq!(
            last,
            &Status::new(Phase::Error, shown).with_detail(json!({"stderr": text})),
            "{engine}: {statuses:#?}"
        );
        let message = last.message.as_deref().unwrap_or_default();
        assert_eq!(message.lines().count(), 17, "{message}");
        assert!(message.lines().any(|line| line == "build line 27"));
        assert!(!message.lines().any(|line| line == "build line 26"));
        let stderr = detail(last)["stderr"].as_str().unwrap_or_default();
        assert!(stderr.lines().any(|line| line == "build line 1"));
        assert_eq!(result, Err(StartError::Reported), "{engine}");
        assert_eq!(builds(&fixture.engine).len(), 1, "{engine}");
        assert_eq!(
            fixture.engine.calls_of("run"),
            Vec::<Vec<String>>::new(),
            "{engine}"
        );
    }

    // A build that printed nothing leaves out the section of its lines.
    let fixture = Fixture::new(json!({"build": "fail", "build_lines": []}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let text = build_error("Docker", &[]);
    assert_eq!(
        text,
        format!(
            "The container image could not be built.\n\nImage: {OWN_IMAGE}\n\nEnsure Docker is \
             running and has internet access for pulling base images."
        )
    );
    let shown = format!(
        "The container image could not be built.\n\nImage: {OWN_IMAGE}\nEnsure Docker is \
         running and has internet access for pulling base images."
    );
    assert_eq!(
        statuses(&log).await.last(),
        Some(&Status::new(Phase::Error, shown).with_detail(json!({"stderr": text})))
    );
}

/// A character whose bytes the build's output gives
/// in two writes reaches its error whole.
#[tokio::test]
async fn a_split_character_in_a_failed_build() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({
        "build": "fail",
        "build_lines": [],
        "build_raw": [{"pipe": "err", "text": "é\n", "split_at": 1, "split_ms": 50}],
    }));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let text = build_error("Docker", &["é".to_owned()]);
    assert_eq!(statuses(&log).await.last(), Some(&image_error(&text)));
}

/// A stop kills the build's group, and the start ends with no status.
#[tokio::test]
async fn a_stop_cancels_a_build() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"build": "hang"}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let stop = async {
        let shown = wait_for_status(&log, LIMIT, |status| says(status, BUILDING)).await;
        assert!(shown, "{:#?}", statuses(&log).await);
        let pid = client_pid(&fixture.engine, is_build).await;
        let began = Instant::now();
        backend.stop(&log).await;
        (pid, began.elapsed())
    };
    let (result, (pid, took)) = tokio::join!(fixture.start(&backend, &log), stop);

    assert_eq!(result, Err(StartError::Superseded));
    assert!(took < Duration::from_secs(3), "the stop took {took:?}");
    assert!(ends(pid).await, "the build client {pid} still runs");
    assert_eq!(with_phase(&log, Phase::Error).await, Vec::<Status>::new());
    assert_eq!(fixture.engine.calls_of("run"), Vec::<Vec<String>>::new());
}

/// A newer start cancels the build of the one before.
#[tokio::test]
async fn a_newer_start_cancels_a_build() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"build": "hang", "build_line_count": 1}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let newer = async {
        let shown = wait_for_status(&log, LIMIT, |status| says(status, BUILDING)).await;
        assert!(shown, "{:#?}", statuses(&log).await);
        // The daemon reads the build's mode before it prints the build's
        // lines, so once the last one shows, the first build hangs on and
        // the newer start's build can be made to end.
        let hangs = wait_for_status(&log, LIMIT, |status| says(status, ONE_STEP)).await;
        assert!(hangs, "{:#?}", statuses(&log).await);
        let pid = client_pid(&fixture.engine, is_build).await;
        fixture.engine.set(json!({"build": "ok"}));
        let _ = fixture.start(&backend, &log).await;
        pid
    };
    let (first, pid) = tokio::join!(fixture.start(&backend, &log), newer);

    assert_eq!(first, Err(StartError::Superseded));
    assert!(ends(pid).await, "the first build client {pid} still runs");
    assert_eq!(
        builds(&fixture.engine).len(),
        2,
        "{:#?}",
        fixture.engine.calls()
    );
}

/// A configured image is pulled, and a pull that works is used at once.
#[tokio::test]
async fn a_configured_image_is_pulled() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({}));
    let backend = fixture.backend(fixture.pull_settings());
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let statuses = statuses(&log).await;
    let mut opened = found("Docker").to_vec();
    opened.push(opening(PULLING));
    assert!(statuses.starts_with(&opened), "{statuses:#?}");
    let calls = fixture.engine.calls();
    assert_eq!(
        fixture.engine.calls_of("pull"),
        [pull_call(PULLED_IMAGE)],
        "{calls:#?}"
    );
    assert_eq!(
        fixture.engine.calls_of("image"),
        Vec::<Vec<String>>::new(),
        "{calls:#?}"
    );
    assert_eq!(fixture.engine.calls_of("buildx"), Vec::<Vec<String>>::new());
    assert_eq!(builds(&fixture.engine), Vec::<Vec<String>>::new());
}

/// A stop kills the pull's group, and the start ends with no status and no
/// fallback.
#[tokio::test]
async fn a_stop_cancels_a_pull() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"pull": "hang"}));
    let backend = fixture.backend(fixture.pull_settings());
    let log = StatusLog::new();
    let is_pull = |args: &[String]| args.first().is_some_and(|first| first == "pull");

    let stop = async {
        let shown = wait_for_status(&log, LIMIT, |status| says(status, PULLING)).await;
        assert!(shown, "{:#?}", statuses(&log).await);
        let pid = client_pid(&fixture.engine, is_pull).await;
        let began = Instant::now();
        backend.stop(&log).await;
        (pid, began.elapsed())
    };
    let (result, (pid, took)) = tokio::join!(fixture.start(&backend, &log), stop);

    assert_eq!(result, Err(StartError::Superseded));
    assert!(took < Duration::from_secs(3), "the stop took {took:?}");
    assert!(ends(pid).await, "the pull client {pid} still runs");
    assert_eq!(with_phase(&log, Phase::Error).await, Vec::<Status>::new());
    let listed = calls_as_strings(&fixture.engine);
    let pulled = listed
        .iter()
        .position(|args| is_pull(args))
        .expect("the pull");
    assert!(
        listed[pulled + 1..].iter().all(|args| args
            .first()
            .is_none_or(|first| first != "image" && first != "run")),
        "{listed:#?}"
    );
}

/// A failed pull falls back to the image already there.
#[tokio::test]
async fn a_failed_pull_falls_back_to_a_local_copy() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"pull": "fail", "images": {PULLED_IMAGE: null}}));
    let backend = fixture.backend(fixture.pull_settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    let listed = calls_as_strings(&fixture.engine);
    let pulled = listed
        .iter()
        .position(|args| args == &pull_call(PULLED_IMAGE))
        .unwrap_or_else(|| panic!("no pull in {listed:#?}"));
    assert_eq!(
        listed.get(pulled + 1),
        Some(&image_inspect(PULLED_IMAGE)),
        "{listed:#?}"
    );
    let statuses = statuses(&log).await;
    assert!(no_error_of_its_own(&statuses, &result), "{statuses:#?}");
}

/// A failed pull with no image to fall back to.
#[tokio::test]
async fn a_failed_pull_without_a_local_copy_fails() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"pull": "fail"}));
    let backend = fixture.backend(fixture.pull_settings());
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let text = pull_error(PULLED_IMAGE, "Error: fake pull failed");
    assert_eq!(statuses(&log).await.last(), Some(&image_error(&text)));
}

/// A failed pull shows what the registry answered.
/// The screen shows the last 15 lines of the pull's output, and Show
/// details all of it.
#[tokio::test]
async fn a_failed_pull_keeps_the_registrys_answer() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let pull = |fixture: &Fixture, pull_on_start| {
        fixture.backend(ContainerSettings {
            image: Some("me/img".to_owned()),
            tag: Some("1".to_owned()),
            pull_on_start,
            ..fixture.settings()
        })
    };
    let answer = "pull access denied for me/img:1";
    for pull_on_start in [true, false] {
        let fixture = Fixture::new(json!({"pull": "fail", "pull_lines": [answer]}));
        let backend = pull(&fixture, pull_on_start);
        let log = StatusLog::new();

        let _ = fixture.start(&backend, &log).await;

        let text = pull_error("me/img:1", answer);
        let statuses = statuses(&log).await;
        assert_eq!(
            statuses.last(),
            Some(&image_error(&text)),
            "{pull_on_start}"
        );
        assert_eq!(statuses.last().and_then(|s| s.message.clone()), Some(text));
    }

    let lines: Vec<String> = (1..=20).map(|n| format!("pull line {n}")).collect();
    let fixture = Fixture::new(json!({"pull": "fail", "pull_lines": lines}));
    let backend = pull(&fixture, true);
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let text = pull_error("me/img:1", &lines.join("\n"));
    let statuses = statuses(&log).await;
    let last = statuses.last().expect("a status");
    assert_eq!(last, &image_error(&text));
    let message = last.message.as_deref().unwrap_or_default();
    assert!(
        message.lines().any(|line| line == "pull line 6"),
        "{message}"
    );
    assert!(
        !message.lines().any(|line| line == "pull line 5"),
        "{message}"
    );
    let stderr = detail(last)["stderr"].as_str().unwrap_or_default();
    assert!(stderr.lines().any(|line| line == "Error: pull line 1"));
}

/// A pull that failed and printed nothing says how it
/// ended, and one past its limit says so before what it printed.
#[tokio::test]
async fn a_pull_that_says_nothing_or_hangs() {
    let _serial = ONE_AT_A_TIME.lock().await;
    for engine in ["docker", "podman"] {
        let fixture = Fixture::new(json!({
            "pull": "fail",
            "pull_lines": [],
            "machine_socket": "",
        }));
        let backend = fixture.backend(ContainerSettings {
            engine: Some(engine.to_owned()),
            ..fixture.pull_settings()
        });
        let log = StatusLog::new();

        let _ = fixture.start(&backend, &log).await;

        let text = pull_error(PULLED_IMAGE, &format!("{engine} exited with status 1."));
        assert_eq!(
            statuses(&log).await.last(),
            Some(&image_error(&text)),
            "{engine}"
        );
    }

    let fixture = Fixture::new(json!({"pull": "hang"}));
    let limits = ContainerLimits {
        pull: Duration::from_secs(1),
        ..ContainerLimits::default()
    };
    let backend = fixture.backend(fixture.pull_settings()).with_limits(limits);
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    // The fake's hanging pull prints `Pulling <image>` before it hangs.
    let error = format!("The pull did not finish within 10 minutes.\nPulling {PULLED_IMAGE}");
    let text = pull_error(PULLED_IMAGE, &error);
    assert_eq!(statuses(&log).await.last(), Some(&image_error(&text)));
}

/// A pull that would not start fails as a failed pull does,
/// and its error's last line says why it would not start. The engine's
/// program is moved away while the leftover's `rm` waits in the daemon, so
/// the pull is the first command that cannot start.
#[tokio::test]
async fn a_pull_that_cannot_start_says_why() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({
        "rm_ms": 2000,
        "containers": [leftover('a', "exited", "demo-app")],
    }));
    let backend = fixture.backend(fixture.pull_settings());
    let log = StatusLog::new();
    let program = fixture.engine.program(Docker);
    let moved = fixture.engine.bin().join(format!("moved{EXE_SUFFIX}"));

    let move_program = async {
        let _ = client_pid(&fixture.engine, |args| {
            args.first().is_some_and(|first| first == "rm")
        })
        .await;
        // Windows can refuse a running program's file for a moment; a
        // rename, unlike a removal, works there once it is let go.
        let renamed = wait_until(
            || fs::rename(&program, &moved).is_ok(),
            Duration::from_secs(1),
        )
        .await;
        assert!(renamed, "the engine's program was not moved");
    };
    let (result, ()) = tokio::join!(fixture.start(&backend, &log), move_program);

    let why = Command::new(&program)
        .spawn()
        .expect_err("the engine's program is gone")
        .to_string();
    let statuses = statuses(&log).await;
    assert!(statuses.contains(&opening(PULLING)), "{statuses:#?}");
    let text = pull_error(PULLED_IMAGE, &format!("Could not run docker pull: {why}"));
    assert_eq!(ends_with_error(&statuses, &screen_message(&text)), text);
    let message = statuses.last().and_then(|s| s.message.as_deref());
    let last_line = format!("Error: Could not run docker pull: {why}");
    assert_eq!(
        message.and_then(|m| m.lines().last()),
        Some(last_line.as_str())
    );
    assert_eq!(result, Err(StartError::Reported));
    assert_eq!(fixture.engine.calls_of("pull"), Vec::<Vec<String>>::new());
}

/// A pull past its limit fails as a failed pull does.
#[tokio::test]
async fn a_pull_past_its_limit_fails() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"pull": "hang"}));
    let limits = ContainerLimits {
        pull: Duration::from_secs(1),
        ..ContainerLimits::default()
    };
    let backend = fixture.backend(fixture.pull_settings()).with_limits(limits);
    let log = StatusLog::new();

    let began = Instant::now();
    let _ = fixture.start(&backend, &log).await;
    let took = began.elapsed();

    let error = format!("The pull did not finish within 10 minutes.\nPulling {PULLED_IMAGE}");
    let text = pull_error(PULLED_IMAGE, &error);
    assert_eq!(statuses(&log).await.last(), Some(&image_error(&text)));
    assert!(took < Duration::from_secs(5), "the start took {took:?}");
}

/// With `pull_on_start` off, an image already there is used.
#[tokio::test]
async fn pull_on_start_false_uses_a_local_image() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"images": {PULLED_IMAGE: null}}));
    let settings = ContainerSettings {
        pull_on_start: false,
        ..fixture.pull_settings()
    };
    let backend = fixture.backend(settings);
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    assert_eq!(
        fixture.engine.calls_of("image"),
        [image_inspect(PULLED_IMAGE)]
    );
    assert_eq!(fixture.engine.calls_of("pull"), Vec::<Vec<String>>::new());
    assert_eq!(
        with_phase(&log, Phase::DownloadingRuntime).await,
        Vec::<Status>::new()
    );
}

/// With `pull_on_start` off, a missing image is pulled, with no fallback when
/// the pull fails.
#[tokio::test]
async fn pull_on_start_false_pulls_a_missing_image_with_no_fallback() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"pull": "fail"}));
    let settings = ContainerSettings {
        pull_on_start: false,
        ..fixture.pull_settings()
    };
    let backend = fixture.backend(settings);
    let log = StatusLog::new();

    let _ = fixture.start(&backend, &log).await;

    let statuses = statuses(&log).await;
    assert!(statuses.contains(&opening(PULLING)), "{statuses:#?}");
    let listed = calls_as_strings(&fixture.engine);
    let pulled = listed
        .iter()
        .position(|args| args == &pull_call(PULLED_IMAGE))
        .unwrap_or_else(|| panic!("no pull in {listed:#?}"));
    let inspects = |calls: &[Vec<String>]| {
        calls
            .iter()
            .filter(|args| args.first().is_some_and(|first| first == "image"))
            .cloned()
            .collect::<Vec<Vec<String>>>()
    };
    assert_eq!(
        inspects(&listed[..pulled]),
        [image_inspect(PULLED_IMAGE)],
        "{listed:#?}"
    );
    assert_eq!(
        inspects(&listed[pulled + 1..]),
        Vec::<Vec<String>>::new(),
        "{listed:#?}"
    );
    let text = pull_error(PULLED_IMAGE, "Error: fake pull failed");
    assert_eq!(statuses.last(), Some(&image_error(&text)));
}

/// With no Dockerfile, the app's own image must already be there.
#[tokio::test]
async fn no_dockerfile_uses_a_local_image_or_fails() {
    let _serial = ONE_AT_A_TIME.lock().await;
    for present in [true, false] {
        let images = if present {
            json!({OWN_IMAGE: null})
        } else {
            json!({})
        };
        let fixture = Fixture::new(json!({"images": images}));
        fs::remove_file(fixture.resources().join("dockerfiles").join("Dockerfile"))
            .expect("remove the Dockerfile");
        let backend = fixture.backend(fixture.settings());
        let log = StatusLog::new();

        let result = fixture.start(&backend, &log).await;

        let statuses = statuses(&log).await;
        assert_eq!(
            fixture.engine.calls_of("image"),
            [image_inspect(OWN_IMAGE)],
            "{present}"
        );
        assert_eq!(builds(&fixture.engine), Vec::<Vec<String>>::new());
        if present {
            assert!(no_error_of_its_own(&statuses, &result), "{statuses:#?}");
        } else {
            assert_eq!(statuses.last(), Some(&image_error(NO_DOCKERFILE)));
        }
    }
}

/// An app with no Dockerfile folder at all and no image
/// says so first, in plain words; the screen leaves out the blank lines.
#[tokio::test]
async fn no_image_and_no_dockerfile() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({}));
    fs::remove_dir_all(fixture.resources().join("dockerfiles"))
        .expect("remove the Dockerfile folder");
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    let shown = "The container image could not be found, and the app has no Dockerfile to build \
                 it from.\n\nImage: shinytauri/demo-app:4.6.2\nEither:\n- Set container.image \
                 in _shinytauri.yml to a registry image\n- Rebuild the app with the container \
                 strategy to embed the Dockerfile";
    let statuses = statuses(&log).await;
    assert_eq!(
        statuses.last(),
        Some(&Status::new(Phase::Error, shown).with_detail(json!({"stderr": NO_DOCKERFILE}))),
        "{statuses:#?}"
    );
    assert_eq!(result, Err(StartError::Reported));
    assert_eq!(builds(&fixture.engine), Vec::<Vec<String>>::new());
    assert_eq!(fixture.engine.calls_of("run"), Vec::<Vec<String>>::new());
}

/// A Dockerfile that is there but cannot be read ends the
/// start, before any image is looked at, rather than reading as no
/// Dockerfile and starting the image already there.
#[cfg(unix)]
#[tokio::test]
async fn an_unreadable_dockerfile_ends_the_start() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: geteuid only reads this process's user id.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: root reads a file of mode 000");
        return;
    }
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"images": {OWN_IMAGE: null}}));
    let dockerfile = fixture.resources().join("dockerfiles").join("Dockerfile");
    fs::set_permissions(&dockerfile, fs::Permissions::from_mode(0o000))
        .expect("make the Dockerfile unreadable");
    let error = fs::read(&dockerfile)
        .expect_err("the Dockerfile cannot be read")
        .to_string();
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    let text = format!("The files the container image is built from could not be read.\n\n{error}");
    assert_eq!(statuses(&log).await.last(), Some(&image_error(&text)));
    assert_eq!(result, Err(StartError::Reported));
    assert_eq!(fixture.engine.calls_of("image"), Vec::<Vec<String>>::new());
    assert_eq!(builds(&fixture.engine), Vec::<Vec<String>>::new());
}

// --- The container backend: the app copy ---

/// `ps -a -q --filter label=io.shinytauri.app=demo-app --filter
/// status=created --filter status=running --filter status=paused`, the
/// listing before old app copies are deleted.
const RUNNING_LISTING: [&str; 11] = [
    "ps",
    "-a",
    "-q",
    "--filter",
    "label=io.shinytauri.app=demo-app",
    "--filter",
    "status=created",
    "--filter",
    "status=running",
    "--filter",
    "status=paused",
];

/// `<home>/.shinytauri/containers/demo-app`, which holds the app's copies
/// and their lock.
fn copies_in(home: &Path) -> PathBuf {
    home.join(".shinytauri").join("containers").join("demo-app")
}

/// `app-<the first 16 hex of the fingerprint of <resources>/app>`, the name
/// of the app's current copy.
fn copy_name(fixture: &Fixture) -> String {
    let app = fixture.resources().join("app");
    format!(
        "app-{}",
        app_fingerprint(&app, None).expect("the app's fingerprint")
    )
}

/// The names in `copies` that start with `prefix`, sorted.
fn named(copies: &Path, prefix: &str) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(copies)
        .expect("the copies' folder")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .into_string()
                .expect("a name")
        })
        .filter(|name| name.starts_with(prefix))
        .collect();
    names.sort();
    names
}

/// The app's own image current in the fake, so that a start goes on to the
/// copy without a build.
fn with_current_image(cfg: Value) -> Fixture {
    let fixture = Fixture::new(cfg);
    fixture
        .engine
        .set(json!({"images": fixture.current_image()}));
    fixture
}

/// Removes every container of the fake's daemon but those in `keep`, with
/// the fake CLI's `rm -f`.
fn remove_containers_but(engine: &FakeEngine, keep: &[String]) {
    for id in container_ids(engine) {
        if !keep.contains(&id) {
            let out = engine.cli(Docker, &["rm", "-f", &id]);
            assert!(out.status.success(), "{out:?}");
        }
    }
}

/// Starts, stops, removes the containers but those in `keep`, changes
/// `app.R`, and starts again; gives the two copies' names and the second
/// start's result and statuses.
async fn start_again_with_a_changed_app(
    fixture: &Fixture,
    keep: &[String],
) -> (String, String, Result<u16, StartError>, Vec<Status>) {
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let _ = fixture.start(&backend, &log).await;
    backend.stop(&log).await;
    remove_containers_but(&fixture.engine, keep);
    let old = copy_name(fixture);
    let app_r = fixture.resources().join("app").join("app.R");
    fs::write(app_r, "library(shiny)\n# changed\n").expect("change app.R");
    let new = copy_name(fixture);
    let log = StatusLog::new();
    let result = fixture.start(&backend, &log).await;
    (old, new, result, statuses(&log).await)
}

/// The first start copies the app into `app-<fp>` beside the lock.
#[tokio::test]
async fn the_first_start_copies_the_app() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    let copies = copies_in(&fixture.home());
    let copy = copies.join(copy_name(&fixture));
    let source = fixture.resources().join("app").join("app.R");
    assert_eq!(
        fs::read(copy.join("app.R")).expect("the copy's app.R"),
        fs::read(source).expect("the app's app.R")
    );
    assert_eq!(named(&copies, "app.part-"), Vec::<String>::new());
    assert!(copies.join(".lock").is_file());
    let statuses = statuses(&log).await;
    assert!(no_error_of_its_own(&statuses, &result), "{statuses:#?}");
}

/// A copy for the same fingerprint is used as it is.
#[tokio::test]
async fn a_later_start_reuses_the_copy() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let copies = copies_in(&fixture.home());

    let _ = fixture.start(&backend, &log).await;
    backend.stop(&log).await;
    let copy = copies.join(copy_name(&fixture));
    fs::write(copy.join("marker"), "kept").expect("write the marker");
    let result = fixture.start(&backend, &log).await;

    assert!(copy.join("marker").is_file(), "the copy was made again");
    assert_eq!(named(&copies, "app-"), [copy_name(&fixture)]);
    let statuses = statuses(&log).await;
    assert!(no_error_of_its_own(&statuses, &result), "{statuses:#?}");
}

/// A changed app gets a copy of its own, and the old one is deleted once `ps`
/// lists no container of the app.
#[tokio::test]
async fn a_changed_app_gets_a_new_copy_and_the_old_one_goes() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));

    let (old, new, result, statuses) = start_again_with_a_changed_app(&fixture, &[]).await;

    assert_ne!(old, new);
    assert_eq!(named(&copies_in(&fixture.home()), "app-"), [new]);
    let listings = fixture.engine.calls_of("ps");
    assert!(
        listings.contains(&RUNNING_LISTING.map(str::to_owned).to_vec()),
        "{listings:#?}"
    );
    assert!(no_error_of_its_own(&statuses, &result), "{statuses:#?}");
}

/// An old copy stays while a container of the app runs, since
/// it may have that copy mounted.
#[tokio::test]
async fn an_old_copy_stays_while_a_container_runs() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let running = leftover('a', "running", "demo-app");
    let fixture = with_current_image(json!({"containers": [running]}));
    let keep = ['a'.to_string().repeat(64)];

    let (old, new, result, statuses) = start_again_with_a_changed_app(&fixture, &keep).await;

    let mut both = vec![old, new];
    both.sort();
    assert_eq!(named(&copies_in(&fixture.home()), "app-"), both);
    let listings = fixture.engine.calls_of("ps");
    assert!(
        listings.contains(&RUNNING_LISTING.map(str::to_owned).to_vec()),
        "{listings:#?}"
    );
    assert!(no_error_of_its_own(&statuses, &result), "{statuses:#?}");
}

/// A copy that a crash interrupted is deleted at the next start.
#[tokio::test]
async fn an_interrupted_copy_is_cleaned_up() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let copies = copies_in(&fixture.home());
    let part = copies.join("app.part-1-0000000000000000");
    fs::create_dir_all(&part).expect("an interrupted copy");
    fs::write(part.join("x"), "half").expect("a file in it");
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert_eq!(named(&copies, "app.part-"), Vec::<String>::new());
    assert!(copies.join(copy_name(&fixture)).is_dir());
    let statuses = statuses(&log).await;
    assert!(no_error_of_its_own(&statuses, &result), "{statuses:#?}");
}

/// Makes every folder under the path it holds writable again when dropped,
/// so that the temporary folder can be removed after a test made one
/// read-only, wherever a start has since moved it.
#[cfg(unix)]
struct WritableWhenDropped(PathBuf);

#[cfg(unix)]
impl Drop for WritableWhenDropped {
    fn drop(&mut self) {
        fn walk(folder: &Path) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(folder, fs::Permissions::from_mode(0o755));
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    walk(&entry.path());
                }
            }
        }
        walk(&self.0);
    }
}

/// An old copy is renamed to an `app.part-*` before it is
/// deleted. A delete that stops partway, at files a root Docker daemon
/// wrote (here a read-only folder), then leaves a part that the next start
/// tries again, never a gutted `app-<fp>` that step 1 would reuse when that
/// version comes back.
#[cfg(unix)]
#[tokio::test]
async fn a_half_deleted_old_copy_is_never_reused() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: geteuid only reads this process's user id.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: root may delete inside a read-only folder");
        return;
    }
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let copies = copies_in(&fixture.home());
    let _writable = WritableWhenDropped(copies.clone());
    let app_r = fixture.resources().join("app").join("app.R");
    let first_text = fs::read(&app_r).expect("the app's app.R");
    let first_time = fs::metadata(&app_r)
        .and_then(|metadata| metadata.modified())
        .expect("app.R's modification time");
    let backend = fixture.backend(fixture.settings());

    // The first version's copy gets a folder whose files cannot be deleted.
    let log = StatusLog::new();
    let _ = fixture.start(&backend, &log).await;
    backend.stop(&log).await;
    remove_containers_but(&fixture.engine, &[]);
    let first = copy_name(&fixture);
    let data = copies.join(&first).join("data");
    fs::create_dir(&data).expect("a folder in the copy");
    fs::write(data.join("written_by_root"), "x").expect("a file in it");
    fs::set_permissions(&data, fs::Permissions::from_mode(0o555)).expect("make it read-only");

    // The second version's start deletes that copy as far as it can.
    fs::write(&app_r, "library(shiny)\n# changed\n").expect("change app.R");
    let second = copy_name(&fixture);
    let log = StatusLog::new();
    let result = fixture.start(&backend, &log).await;
    backend.stop(&log).await;
    remove_containers_but(&fixture.engine, &[]);
    let second_statuses = statuses(&log).await;
    assert!(
        no_error_of_its_own(&second_statuses, &result),
        "{second_statuses:#?}"
    );
    assert_eq!(named(&copies, "app-"), [second]);
    assert_eq!(named(&copies, "app.part-").len(), 1, "what was left");

    // The first version again: the same size and time, so the same name.
    fs::write(&app_r, &first_text).expect("restore app.R");
    let file = OpenOptions::new()
        .write(true)
        .open(&app_r)
        .expect("open app.R");
    file.set_modified(first_time).expect("restore app.R's time");
    drop(file);
    assert_eq!(copy_name(&fixture), first);
    let log = StatusLog::new();
    let result = fixture.start(&backend, &log).await;

    let copy = copies.join(&first);
    assert_eq!(named(&copy, ""), ["app.R"], "the copy was reused");
    assert_eq!(
        fs::read(copy.join("app.R")).expect("the copy's app.R"),
        first_text
    );
    assert_eq!(named(&copies, "app-"), [first]);
    assert_eq!(named(&copies, "app.part-").len(), 1, "what was left");
    let statuses = statuses(&log).await;
    assert!(no_error_of_its_own(&statuses, &result), "{statuses:#?}");
}

/// Two starts at once take turns under the lock and end with one copy.
#[tokio::test]
async fn two_starts_at_once_share_one_copy() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let (first, second) = (
        fixture.backend(fixture.settings()),
        fixture.backend(fixture.settings()),
    );
    let (first_log, second_log) = (StatusLog::new(), StatusLog::new());

    let (first_result, second_result) = tokio::join!(
        fixture.start(&first, &first_log),
        fixture.start(&second, &second_log)
    );

    let copies = copies_in(&fixture.home());
    assert_eq!(named(&copies, "app-"), [copy_name(&fixture)]);
    assert_eq!(named(&copies, "app.part-"), Vec::<String>::new());
    for (log, result) in [(&first_log, &first_result), (&second_log, &second_result)] {
        let statuses = statuses(log).await;
        assert!(no_error_of_its_own(&statuses, result), "{statuses:#?}");
    }
}

/// An empty `app-<fp>`, as an engine makes for a `-v` source
/// that is missing, is never reused: the app is copied again.
#[tokio::test]
async fn an_empty_copy_is_made_again() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let copies = copies_in(&fixture.home());
    let copy = copies.join(copy_name(&fixture));
    fs::create_dir_all(&copy).expect("an empty copy");
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    let source = fixture.resources().join("app").join("app.R");
    assert_eq!(
        fs::read(copy.join("app.R")).expect("the copy's app.R"),
        fs::read(source).expect("the app's app.R")
    );
    assert_eq!(named(&copies, "app-"), [copy_name(&fixture)]);
    assert_eq!(named(&copies, "app.part-"), Vec::<String>::new());
    assert_eq!(mount_in(&the_run(&fixture.engine)), mount_of(&copy));
    let statuses = statuses(&log).await;
    assert!(no_error_of_its_own(&statuses, &result), "{statuses:#?}");
}

/// Another version of the app that starts while this one's
/// `run` is in flight keeps this one's copy. The lock is held until `run`
/// has made the container, so the other start's `ps` lists it.
#[tokio::test]
async fn another_version_keeps_a_copy_whose_run_is_in_flight() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"run_ms": 2000}));
    let other = fixture.path("other-resources");
    fs::create_dir_all(other.join("app")).expect("the other app's folder");
    fs::write(other.join("app").join("app.R"), "library(shiny)\n# other\n")
        .expect("write the other app.R");
    let dockerfiles = other.join("dockerfiles");
    fs::create_dir_all(&dockerfiles).expect("the other dockerfiles folder");
    for name in ["Dockerfile", "entrypoint.sh"] {
        let from = fixture.resources().join("dockerfiles").join(name);
        fs::copy(from, dockerfiles.join(name)).expect("copy a dockerfiles file");
    }
    let first = fixture.backend(fixture.settings());
    let second = Container::new(
        other.clone(),
        fixture.home(),
        fixture.settings(),
        fixture.discovery(),
    );
    let (first_log, second_log) = (StatusLog::new(), StatusLog::new());

    let later = async {
        client_pid(&fixture.engine, is_run).await;
        fixture.start(&second, &second_log).await
    };
    let (first_result, second_result) = tokio::join!(fixture.start(&first, &first_log), later);

    let copies = copies_in(&fixture.home());
    let first_copy = copy_name(&fixture);
    let second_copy = format!(
        "app-{}",
        app_fingerprint(&other.join("app"), None).expect("the other app's fingerprint")
    );
    assert_ne!(first_copy, second_copy);
    let mut both = vec![first_copy.clone(), second_copy];
    both.sort();
    assert_eq!(named(&copies, "app-"), both);
    assert!(copies.join(&first_copy).join("app.R").is_file());
    let listings = fixture.engine.calls_of("ps");
    assert!(
        listings.contains(&RUNNING_LISTING.map(str::to_owned).to_vec()),
        "{listings:#?}"
    );
    for (log, result) in [(&first_log, &first_result), (&second_log, &second_result)] {
        let statuses = statuses(log).await;
        assert!(result.is_ok(), "{statuses:#?}");
    }
    first.stop(&first_log).await;
    second.stop(&second_log).await;
}

/// A wrapper home whose name holds a space, an apostrophe
/// and a letter outside ASCII holds the copy.
#[tokio::test]
async fn a_home_with_spaces_quotes_and_accents_holds_the_copy() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let home = fixture.path("Zoë O'Brien home");
    fs::create_dir_all(&home).expect("the wrapper home");
    let backend = Container::new(
        fixture.resources(),
        home.clone(),
        fixture.settings(),
        fixture.discovery(),
    );
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    let copy = copies_in(&home).join(copy_name(&fixture));
    let source = fixture.resources().join("app").join("app.R");
    assert_eq!(
        fs::read(copy.join("app.R")).expect("the copy's app.R"),
        fs::read(source).expect("the app's app.R")
    );
    let statuses = statuses(&log).await;
    assert!(no_error_of_its_own(&statuses, &result), "{statuses:#?}");
}

/// On macOS and Linux a link in the app is copied as a link.
#[cfg(unix)]
#[tokio::test]
async fn links_are_copied_as_links() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let www = fixture.resources().join("app").join("www");
    fs::create_dir_all(&www).expect("the app's www folder");
    fs::write(www.join("x.css"), "body {}\n").expect("write x.css");
    std::os::unix::fs::symlink("x.css", www.join("link")).expect("make the link");
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    let link = copies_in(&fixture.home())
        .join(copy_name(&fixture))
        .join("www")
        .join("link");
    let metadata = fs::symlink_metadata(&link).expect("the copy's link");
    assert!(metadata.file_type().is_symlink(), "{metadata:?}");
    assert_eq!(
        fs::read_link(&link).expect("the link's target"),
        Path::new("x.css")
    );
    let statuses = statuses(&log).await;
    assert!(no_error_of_its_own(&statuses, &result), "{statuses:#?}");
}

/// A copy that cannot be made ends the start with an `error` naming the
/// copy's folder.
#[tokio::test]
async fn a_copy_that_fails_reports_the_folder() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let copies = copies_in(&fixture.home());
    fs::create_dir_all(copies.parent().expect("the copies' parent")).expect("its parent");
    fs::write(&copies, "a file in the way").expect("a file where the folder goes");
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    let statuses = statuses(&log).await;
    let last = statuses.last().expect("a status");
    assert_eq!(last.phase, Phase::Error, "{statuses:#?}");
    let opening = format!(
        "Could not copy the app to {}: ",
        copies.join(copy_name(&fixture)).display()
    );
    let message = last.message.as_deref().unwrap_or_default();
    assert!(message.starts_with(&opening), "{message:?}");
    assert_eq!(result, Err(StartError::Reported));
}

/// A start waiting for the lock that another process holds ends at a
/// stop, with no status, and copies nothing.
#[tokio::test]
async fn a_cancel_during_the_lock_wait_settles() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let copies = copies_in(&fixture.home());
    fs::create_dir_all(&copies).expect("the copies' folder");
    let held = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(copies.join(".lock"))
        .expect("open the lock file");
    held.try_lock().expect("the test holds the lock");
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let stop = async {
        // The image's label inspect is the last engine call before the copy.
        let inspected = wait_until(|| !fixture.engine.calls_of("image").is_empty(), LIMIT).await;
        assert!(inspected, "{:#?}", fixture.engine.calls());
        tokio::time::sleep(Duration::from_millis(300)).await;
        let began = Instant::now();
        backend.stop(&log).await;
        began.elapsed()
    };
    let (result, took) = tokio::join!(fixture.start(&backend, &log), stop);
    drop(held);

    assert_eq!(result, Err(StartError::Superseded));
    assert!(took < Duration::from_secs(3), "the stop took {took:?}");
    assert_eq!(with_phase(&log, Phase::Error).await, Vec::<Status>::new());
    assert_eq!(named(&copies, "app-"), Vec::<String>::new());
}

// --- The container backend: run, port, logs and readiness ---

/// `starting_server`'s opening message.
const STARTING: &str = "Starting container...";

/// `server_ready`'s message.
const READY: &str = "Container ready";

/// The error when `port` gives no host port.
const NO_HOST_PORT: &str = "Could not determine the container host port";

/// The one `run` call's arguments.
fn the_run(engine: &FakeEngine) -> Vec<String> {
    let runs = engine.calls_of("run");
    assert_eq!(runs.len(), 1, "{runs:#?}");
    runs.into_iter().next().expect("a run call")
}

/// The value after `--name` in a `run` call.
fn name_in(run: &[String]) -> String {
    let at = run
        .iter()
        .position(|arg| arg == "--name")
        .unwrap_or_else(|| panic!("no --name in {run:?}"));
    run[at + 1].clone()
}

/// The element after the first `-v` in a `run` call: the app copy's mount.
fn mount_in(run: &[String]) -> String {
    let at = run
        .iter()
        .position(|arg| arg == "-v")
        .unwrap_or_else(|| panic!("no -v in {run:?}"));
    run[at + 1].clone()
}

/// The elements of a `run` call after `HOST=0.0.0.0`.
fn after_host(run: &[String]) -> &[String] {
    let at = run
        .iter()
        .position(|arg| arg == "HOST=0.0.0.0")
        .unwrap_or_else(|| panic!("no HOST in {run:?}"));
    &run[at + 1..]
}

/// `<copy>:/app`, with `:z` on Linux, the copy written as this system
/// writes it.
fn mount_of(copy: &Path) -> String {
    let mut mount = copy.as_os_str().to_owned();
    mount.push(if Os::current() == Os::Linux {
        ":/app:z"
    } else {
        ":/app"
    });
    mount.into_string().expect("a mount in UTF-8")
}

/// Whether `name` is a container name: `shinytauri-` and 16 lowercase hex
/// characters.
fn is_container_name(name: &str) -> bool {
    name.strip_prefix("shinytauri-").is_some_and(|hex| {
        hex.len() == 16
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// The `starting_server` statuses that show a log line, not the opening one.
fn log_statuses(statuses: &[Status]) -> Vec<&Status> {
    statuses
        .iter()
        .filter(|s| s.phase == Phase::StartingServer && !says(s, STARTING))
        .collect()
}

/// The statuses after the first with `phase`, which must be there.
fn after_phase(statuses: &[Status], phase: Phase) -> &[Status] {
    let at = statuses
        .iter()
        .position(|s| s.phase == phase)
        .unwrap_or_else(|| panic!("no {phase:?} in {statuses:#?}"));
    &statuses[at + 1..]
}

/// The arguments as owned strings.
fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
}

/// Waits up to 5 s for a call with exactly `args`.
async fn called(engine: &FakeEngine, args: &[&str]) -> bool {
    let want = strings(args);
    wait_until(
        || calls_as_strings(engine).contains(&want),
        Duration::from_secs(5),
    )
    .await
}

/// [`Fixture::settings`] with `startup_timeout`.
fn timing_out_in(fixture: &Fixture, startup_timeout: Duration) -> ContainerSettings {
    ContainerSettings {
        startup_timeout,
        ..fixture.settings()
    }
}

/// The start runs the container with the list, follows its logs, reads its
/// port and gives a host port that answers.
#[tokio::test]
async fn a_start_runs_the_container_and_answers() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let port = fixture.start(&backend, &log).await.expect("a host port");

    let mut want = found("Docker").to_vec();
    want.push(Status::new(Phase::StartingServer, STARTING));
    want.push(Status::new(Phase::ServerReady, READY));
    assert_eq!(statuses(&log).await, want);
    let answer = http_get(port);
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer:?}");
    let run = the_run(&fixture.engine);
    let plan = RunPlan {
        slug: "demo-app".to_owned(),
        name: name_in(&run),
        server_port: 3838,
        copy: copies_in(&fixture.home()).join(copy_name(&fixture)),
        volumes: Vec::new(),
        env: Vec::new(),
        image: OWN_IMAGE.to_owned(),
        instance: None,
    };
    let want_run: Vec<String> = run_args(&plan, Os::current())
        .into_iter()
        .map(|arg| arg.into_string().expect("an argument in UTF-8"))
        .collect();
    assert_eq!(run, want_run);
    let id = backend.container_id().expect("the container's ID");
    assert_eq!(id.len(), 12, "{id:?}");
    let containers = fixture.engine.containers();
    assert_eq!(containers.len(), 1, "{containers:#?}");
    let full = containers[0]["id"].as_str().expect("an ID");
    assert!(full.starts_with(&id), "{id} {full}");
    let calls = calls_as_strings(&fixture.engine);
    let at = |args: &[&str]| {
        let want = strings(args);
        calls
            .iter()
            .position(|call| call == &want)
            .unwrap_or_else(|| panic!("no {args:?} in {calls:#?}"))
    };
    let ran = calls.iter().position(|call| call == &run).expect("the run");
    let ported = at(&["port", &id, "3838/tcp"]);
    let followed = at(&["logs", "-f", &id]);
    // Both come after `run`, which has answered before either starts. The
    // fake logs a call when its process starts, so the order of `logs -f`
    // and `port`, started a moment apart, is the OS's, not the wrapper's:
    // `the_follower_starts_before_port` pins the wrapper's.
    assert!(ran < followed && ran < ported, "{calls:#?}");
    assert!(backend.is_running());
}

/// The copy's mount is one argument, byte for byte, when
/// the wrapper home holds a space, an apostrophe and a letter outside
/// ASCII.
#[tokio::test]
async fn the_copy_mounts_from_a_home_with_spaces_quotes_and_accents() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let home = fixture.path("Zoë O'Brien home");
    fs::create_dir_all(&home).expect("the wrapper home");
    let backend = Container::new(
        fixture.resources(),
        home.clone(),
        fixture.settings(),
        fixture.discovery(),
    );
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert!(result.is_ok(), "{:#?}", statuses(&log).await);
    let copy = home
        .join(".shinytauri")
        .join("containers")
        .join("demo-app")
        .join(copy_name(&fixture));
    let run = the_run(&fixture.engine);
    assert!(run.contains(&mount_of(&copy)), "{run:#?}");
}

/// Two starts at once mount the one copy they share.
#[tokio::test]
async fn two_starts_mount_the_same_copy() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let (first, second) = (
        fixture.backend(fixture.settings()),
        fixture.backend(fixture.settings()),
    );
    let (first_log, second_log) = (StatusLog::new(), StatusLog::new());

    let (first_result, second_result) = tokio::join!(
        fixture.start(&first, &first_log),
        fixture.start(&second, &second_log)
    );

    assert!(first_result.is_ok(), "{:#?}", statuses(&first_log).await);
    assert!(second_result.is_ok(), "{:#?}", statuses(&second_log).await);
    let runs = fixture.engine.calls_of("run");
    assert_eq!(runs.len(), 2, "{runs:#?}");
    let copy = copies_in(&fixture.home()).join(copy_name(&fixture));
    assert_eq!(mount_in(&runs[0]), mount_of(&copy));
    assert_eq!(mount_in(&runs[1]), mount_of(&copy));
}

/// Each start draws a name of its own.
#[tokio::test]
async fn each_start_gets_a_fresh_name() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let first = fixture.start(&backend, &log).await;
    backend.stop(&log).await;
    let second = fixture.start(&backend, &log).await;

    assert!(
        first.is_ok() && second.is_ok(),
        "{:#?}",
        statuses(&log).await
    );
    let names: Vec<String> = fixture
        .engine
        .calls_of("run")
        .iter()
        .map(|run| name_in(run))
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(
        names.iter().all(|name| is_container_name(name)),
        "{names:?}"
    );
    assert_ne!(names[0], names[1]);
}

/// Each env pair reaches `run` as one `-e` element, its
/// value byte for byte.
#[tokio::test]
async fn env_values_reach_run_as_one_argument_each() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let pairs = [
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
    ];
    let settings = ContainerSettings {
        env: pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect(),
        ..fixture.settings()
    };
    let backend = fixture.backend(settings);
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert!(result.is_ok(), "{:#?}", statuses(&log).await);
    let mut want = Vec::new();
    for pair in [
        "A=a b", "B=x=y", "C=\"q\"", "D='s'", "E=$HOME", "F=l1\nl2", "G=ü", "H=4.1", "I=3",
        "J=-0.5", "K=true", "L=false",
    ] {
        want.extend(strings(&["-e", pair]));
    }
    want.push(OWN_IMAGE.to_owned());
    let run = the_run(&fixture.engine);
    assert_eq!(after_host(&run), want);
}

/// The user's volumes come after the app's mount and env, in file
/// order, each host side as written.
#[tokio::test]
async fn user_volumes_follow_the_app_mount() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let data = fixture.path("data");
    fs::create_dir_all(&data).expect("the data folder");
    let data = data.to_str().expect("a path in UTF-8").to_owned();
    let settings = ContainerSettings {
        volumes: vec![
            (data.clone(), json!("/data")),
            ("mydata".to_owned(), json!("/cache:ro")),
        ],
        ..fixture.settings()
    };
    let backend = fixture.backend(settings);
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert!(result.is_ok(), "{:#?}", statuses(&log).await);
    let run = the_run(&fixture.engine);
    let host = format!("{data}:/data");
    assert_eq!(
        after_host(&run),
        strings(&["-v", &host, "-v", "mydata:/cache:ro", OWN_IMAGE])
    );
}

/// A warning line before `run`'s ID is passed over.
#[tokio::test]
async fn a_warning_line_before_the_id_is_skipped() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"run": "warn"}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert!(result.is_ok(), "{:#?}", statuses(&log).await);
    let containers = fixture.engine.containers();
    let full = containers[0]["id"].as_str().expect("an ID");
    assert_eq!(
        fixture.engine.calls_of("port"),
        [strings(&["port", &full[..12], "3838/tcp"])]
    );
}

/// Podman's `port` answer starts with a space.
#[tokio::test]
async fn podman_reads_its_port_with_a_leading_space() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"machine_socket": "", "port": "podman"}));
    let settings = ContainerSettings {
        engine: Some("podman".to_owned()),
        ..fixture.settings()
    };
    let backend = fixture.backend(settings);
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    let statuses = statuses(&log).await;
    assert!(result.is_ok(), "{statuses:#?}");
    assert_eq!(
        statuses.last(),
        Some(&Status::new(Phase::ServerReady, READY))
    );
}

/// Stdout lines a person can use become `starting_server` statuses, at most
/// one per 250 ms; other stdout lines, such as the server's own log, and
/// stderr lines do not.
#[tokio::test]
async fn log_lines_become_throttled_statuses() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"container": {
        "stdout": (1..=2000).map(|n| format!("Collecting pkg{n}")).collect::<Vec<_>>(),
        "stderr": ["warn line"],
        "flood": 3,
        "ready_after_ms": 1500,
    }}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let began = Instant::now();
    let result = fixture.start(&backend, &log).await;
    let elapsed_ms = began.elapsed().as_millis();

    let statuses = statuses(&log).await;
    assert!(result.is_ok(), "{statuses:#?}");
    let lines = log_statuses(&statuses);
    let most = usize::try_from(elapsed_ms / 250 + 2).expect("a count");
    assert!(
        lines.len() <= most,
        "{} in {elapsed_ms} ms: {lines:#?}",
        lines.len()
    );
    assert!(
        lines.iter().any(|s| says(s, "Installing pkg2000...")),
        "{lines:#?}"
    );
    assert!(
        lines.iter().all(|s| s
            .message
            .as_deref()
            .is_some_and(|m| m.starts_with("Installing pkg"))),
        "{lines:#?}"
    );
    assert!(!lines.iter().any(|s| says(s, "warn line")), "{lines:#?}");
}

/// A `run` that ends non-zero shows the last lines of its
/// stderr, and all of it in the details, and its container is removed by
/// name.
#[tokio::test]
async fn a_failed_run_reports_its_stderr() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"run": "fail"}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert_eq!(result, Err(StartError::Reported));
    let statuses = statuses(&log).await;
    let stderr = ends_with_error(
        &statuses,
        "Failed to start container (exit code 125)\nEngine: docker\nImage: \
         shinytauri/demo-app:4.6.2\nError: Error: fake run failed",
    );
    assert_eq!(stderr, "Error: fake run failed\n");
    let name = name_in(&the_run(&fixture.engine));
    assert!(called(&fixture.engine, &["rm", "-f", &name]).await);
    assert_eq!(fixture.engine.calls_of("port"), Vec::<Vec<String>>::new());
}

/// A character whose bytes a failed `run`'s stderr
/// gives in two writes reaches its error whole.
#[tokio::test]
async fn a_failed_run_keeps_a_split_character() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({
        "run": "fail",
        "run_raw": [{"pipe": "err", "text": "é\n", "split_at": 1, "split_ms": 50}],
    }));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert_eq!(result, Err(StartError::Reported));
    let message = "Failed to start container (exit code 125)\nEngine: docker\nImage: \
                   shinytauri/demo-app:4.6.2\nError: é\nError: fake run failed";
    let stderr = "é\nError: fake run failed\n";
    assert_eq!(
        statuses(&log).await.last(),
        Some(&Status::new(Phase::Error, message).with_detail(json!({"stderr": stderr})))
    );
}

/// Stdout with no ID ends the start, with stdout in the details,
/// and the container is removed by name.
#[tokio::test]
async fn no_id_removes_by_name() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"run": "no_id"}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert_eq!(result, Err(StartError::Reported));
    let statuses = statuses(&log).await;
    let stderr = ends_with_error(
        &statuses,
        "Could not read the container ID from docker run.",
    );
    assert!(stderr.contains("not an id"), "{stderr:?}");
    let name = name_in(&the_run(&fixture.engine));
    assert!(called(&fixture.engine, &["rm", "-f", &name]).await);
    let gone = wait_until(
        || fixture.engine.containers().is_empty(),
        Duration::from_secs(3),
    )
    .await;
    assert!(gone, "{:#?}", fixture.engine.containers());
}

/// A `run` past its limit ends the start, and the container
/// it left is removed by name once the client has ended.
#[tokio::test]
async fn a_hung_run_is_removed_by_name_at_its_limit() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"run": "hang_created"}));
    let limits = ContainerLimits {
        run: Duration::from_secs(1),
        ..ContainerLimits::default()
    };
    let backend = fixture.backend(fixture.settings()).with_limits(limits);
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert_eq!(result, Err(StartError::Reported));
    let statuses = statuses(&log).await;
    assert_eq!(
        statuses.last(),
        Some(&Status::new(
            Phase::Error,
            "Failed to run docker: no answer within 1 second"
        )),
        "{statuses:#?}"
    );
    let run = the_run(&fixture.engine);
    let name = name_in(&run);
    assert!(called(&fixture.engine, &["rm", "-f", &name]).await);
    let calls = calls_as_strings(&fixture.engine);
    let ran = calls.iter().position(|call| call == &run).expect("the run");
    let removed = calls
        .iter()
        .position(|call| call == &strings(&["rm", "-f", &name]))
        .expect("the rm");
    assert!(ran < removed, "{calls:#?}");
    let gone = wait_until(
        || fixture.engine.containers().is_empty(),
        Duration::from_secs(3),
    )
    .await;
    assert!(gone, "{:#?}", fixture.engine.containers());
}

/// No host port removes the container, with no stop
/// statuses, and leaves no container ID.
#[tokio::test]
async fn a_missing_host_port_removes_the_container() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"port": "none"}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert_eq!(result, Err(StartError::Reported));
    let statuses = statuses(&log).await;
    assert_eq!(
        statuses.last(),
        Some(&Status::new(Phase::Error, NO_HOST_PORT)),
        "{statuses:#?}"
    );
    let ports = fixture.engine.calls_of("port");
    assert_eq!(ports.len(), 1, "{ports:#?}");
    let id = ports[0][1].clone();
    assert!(called(&fixture.engine, &["stop", "-t", "3", &id]).await);
    assert!(called(&fixture.engine, &["rm", "-f", &id]).await);
    let stops = [Phase::StoppingServer, Phase::Cleanup, Phase::AppExit];
    assert!(
        !statuses.iter().any(|s| stops.contains(&s.phase)),
        "{statuses:#?}"
    );
    assert!(!backend.is_running());
    assert_eq!(backend.container_id(), None);
}

/// An engine that never names the host port fails the
/// start once `ContainerLimits.port` has passed, well before the 30 s
/// default, and the container is removed.
#[tokio::test]
async fn a_port_that_never_answers_fails_and_removes() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"port": "hang"}));
    let limits = ContainerLimits {
        port: Duration::from_secs(1),
        ..ContainerLimits::default()
    };
    let backend = fixture.backend(fixture.settings()).with_limits(limits);
    let log = StatusLog::new();

    let began = Instant::now();
    let result = fixture.start(&backend, &log).await;
    let took = began.elapsed();

    assert_eq!(result, Err(StartError::Reported));
    let statuses = statuses(&log).await;
    assert_eq!(
        statuses.last(),
        Some(&Status::new(Phase::Error, NO_HOST_PORT)),
        "{statuses:#?}"
    );
    assert!(
        took >= Duration::from_secs(1) && took < PORT_LIMIT,
        "the start ended after {took:?}"
    );
    let ports = fixture.engine.calls_of("port");
    assert_eq!(ports.len(), 1, "{ports:#?}");
    let id = ports[0][1].clone();
    assert!(called(&fixture.engine, &["rm", "-f", &id]).await);
    assert!(no_containers(&fixture.engine).await);
    assert_eq!(backend.container_id(), None);
}

/// A server that never answers ends with the container's
/// logs in the details, and the container is removed.
#[tokio::test]
async fn a_timeout_reports_the_logs_and_removes_the_container() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"container": {
        "mode": "never",
        "stdout": ["out1"],
        "stderr": ["err1"],
        "after_follow": ["late"],
    }}));
    let settings = timing_out_in(&fixture, Duration::from_secs(2));
    let backend = fixture.backend(settings);
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    assert_eq!(result, Err(StartError::Reported));
    let ports = fixture.engine.calls_of("port");
    assert_eq!(ports.len(), 1, "{ports:#?}");
    let id = ports[0][1].clone();
    let statuses = statuses(&log).await;
    let message = format!(
        "Container server failed to start within 2 seconds.\n\nContainer ID: {id}\nImage: \
         shinytauri/demo-app:4.6.2\n\nPossible causes:\n- Container image does not contain \
         required dependencies\n- App has errors that prevent it from starting\n- Port 3838 \
         conflict inside the container"
    );
    let stderr = ends_with_error(&statuses, &message);
    let out = stderr.find("out1").expect("out1 in the details");
    let err = stderr.find("err1").expect("err1 in the details");
    assert!(out < err, "{stderr:?}");
    assert!(
        fixture
            .engine
            .calls_of("logs")
            .contains(&strings(&["logs", "--tail", "5000", &id]))
    );
    assert!(called(&fixture.engine, &["stop", "-t", "3", &id]).await);
    assert!(called(&fixture.engine, &["rm", "-f", &id]).await);
    assert!(!backend.is_running());
    assert_eq!(backend.container_id(), None);
}

/// The record names the container that runs.
#[tokio::test]
async fn the_record_names_the_running_container() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert!(result.is_ok(), "{:#?}", statuses(&log).await);
    let name = name_in(&the_run(&fixture.engine));
    let id = backend.container_id().expect("the container's ID");
    assert_eq!(recorded(), Some((name, Some(id))));
}

/// A newer start that replaces a slot holding an ID removes
/// that container quietly, with none of a stop's statuses, and keeps its
/// own.
#[tokio::test]
async fn a_newer_start_removes_the_ready_container() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let first = fixture.start(&backend, &log).await;
    assert!(first.is_ok(), "{:#?}", statuses(&log).await);
    let a = backend.container_id().expect("A's ID");
    let second = fixture.start(&backend, &log).await;

    assert!(second.is_ok(), "{:#?}", statuses(&log).await);
    let b = backend.container_id().expect("B's ID");
    assert_ne!(a, b);
    assert!(
        called(&fixture.engine, &["stop", "-t", "3", &a]).await,
        "{:#?}",
        calls_as_strings(&fixture.engine)
    );
    assert!(
        called(&fixture.engine, &["rm", "-f", &a]).await,
        "{:#?}",
        calls_as_strings(&fixture.engine)
    );
    let runs = fixture.engine.calls_of("run");
    assert_eq!(runs.len(), 2, "{runs:#?}");
    let b_name = name_in(&runs[1]);
    let only_b = wait_until(
        || {
            let containers = fixture.engine.containers();
            containers.len() == 1
                && containers[0]["name"].as_str() == Some(b_name.as_str())
                && containers[0]["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with(&b))
        },
        Duration::from_secs(3),
    )
    .await;
    assert!(only_b, "{:#?}", fixture.engine.containers());
    assert_eq!(
        fixture.engine.calls_of("stop"),
        [strings(&["stop", "-t", "3", &a])]
    );
    // Each start's own four statuses, and nothing from A's removal: no
    // stopping_server, cleanup, app_exit or error; the last is B's ready.
    let mut each = found("Docker").to_vec();
    each.push(Status::new(Phase::StartingServer, STARTING));
    each.push(Status::new(Phase::ServerReady, READY));
    assert_eq!(statuses(&log).await, [each.clone(), each].concat());
    assert_eq!(recorded(), Some((b_name, Some(b))));
    assert!(backend.is_running());
}

/// A log line's status holds its first 100 characters.
#[tokio::test]
async fn a_long_log_line_is_cut_to_100_characters() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"container": {
        "stdout": [format!("Collecting {}", "y".repeat(300))],
        "ready_after_ms": 1500,
    }}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    let statuses = statuses(&log).await;
    assert!(result.is_ok(), "{statuses:#?}");
    let cut = Status::new(
        Phase::StartingServer,
        format!("Installing {}", "y".repeat(89)),
    );
    assert!(statuses.contains(&cut), "{statuses:#?}");
}

/// No log line becomes a status once the server is ready.
#[tokio::test]
async fn no_log_status_after_ready() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"container": {
        "stdout": ["a"],
        "flood": 2000,
        "ready_after_ms": 300,
    }}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    let statuses = statuses(&log).await;
    assert!(result.is_ok(), "{statuses:#?}");
    let after = after_phase(&statuses, Phase::ServerReady);
    assert!(
        !after.iter().any(|s| s.phase == Phase::StartingServer),
        "{statuses:#?}"
    );
}

/// Readiness asks once per `ready_interval`, not at readiness.rs's 500 ms. The
/// fake's `stop` and `rm` fail, so the container stays with its count: a
/// `stop` that ended it would remove it, as it runs with `--rm`.
#[tokio::test]
async fn readiness_polls_at_the_container_interval() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({
        "container": {"mode": "never"},
        "stop": "fail",
        "rm": "fail",
    }));
    let limits = ContainerLimits {
        ready_interval: Duration::from_millis(1000),
        ..ContainerLimits::default()
    };
    let settings = timing_out_in(&fixture, Duration::from_secs(3));
    let backend = fixture.backend(settings).with_limits(limits);
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert_eq!(result, Err(StartError::Reported));
    let containers = fixture.engine.containers();
    assert_eq!(containers.len(), 1, "{containers:#?}");
    let requests = containers[0]["requests"].as_u64().expect("a count");
    assert!((1..=4).contains(&requests), "{requests} requests");
}

// --- The container backend: watching the container with `wait` ---

/// The end of the reports when the container printed no line that is
/// not blank.
const PRINTED_NOTHING: &str = "It printed nothing that could be read.";

/// The `server_crashed` after ready when Docker is lost.
const LOST: &str = "Lost the connection to Docker.";

/// The `error` before ready when Docker is lost.
const LOST_WHILE_STARTING: &str = "Lost the connection to Docker while the container was starting.";

/// How long a test waits for a report after ready, or for `wait` to start
/// again. The rows before ready time their report against 5 s themselves.
const REPORT_LIMIT: Duration = Duration::from_secs(10);

/// The `error` message for the container `id` of [`OWN_IMAGE`] that ended with
/// `code` before its server answered, ending with `last`: [`its_last_lines`]
/// or [`PRINTED_NOTHING`].
fn stopped_before_ready(code: i64, id: &str, last: &str) -> String {
    format!(
        "The container stopped before the Shiny server was ready (exit code {code}).\n\n\
         Container ID: {id}\nImage: {OWN_IMAGE}\n\n{last}"
    )
}

/// The `server_crashed` message for the container `id` of [`OWN_IMAGE`] that
/// ended with `code` after ready, ending with `last` as in
/// [`stopped_before_ready`].
fn stopped_unexpectedly(code: i64, id: &str, last: &str) -> String {
    format!(
        "The app's container stopped unexpectedly (exit code {code}).\n\n\
         Container ID: {id}\nImage: {OWN_IMAGE}\n\n{last}"
    )
}

/// The end of the reports for a container whose last lines are `lines`.
fn its_last_lines(lines: &[&str]) -> String {
    format!("Last lines of its log:\n{}", lines.join("\n"))
}

/// The fake's settings for a container that never answers and ends with
/// `code` 500 ms after it starts, having logged `out1`, a flood of 500
/// lines and the stderr line `Error in library(x)`.
fn exiting_before_ready(code: i64) -> Value {
    json!({"container": {
        "mode": "never",
        "exit_after_ms": 500,
        "code": code,
        "stdout": ["out1"],
        "flood": 500,
        "stderr": ["Error in library(x)"],
    }})
}

/// The container ID that the one `port` call named.
fn ported_id(engine: &FakeEngine) -> String {
    let ports = engine.calls_of("port");
    assert_eq!(ports.len(), 1, "{ports:#?}");
    ports[0][1].clone()
}

/// The `logs --tail` calls: the reports after an end read the followed tail
/// instead, unless it is empty before ready.
fn tails_read(engine: &FakeEngine) -> Vec<Vec<String>> {
    engine
        .calls_of("logs")
        .into_iter()
        .filter(|args| args.iter().any(|arg| arg == "--tail"))
        .collect()
}

/// How many `wait <id>` calls there have been.
fn waits_on(engine: &FakeEngine, id: &str) -> usize {
    let want = strings(&["wait", id]);
    engine
        .calls_of("wait")
        .iter()
        .filter(|args| **args == want)
        .count()
}

/// Ends the first `wait <id>` client by the pid the fake logged for it.
async fn kill_the_wait(engine: &FakeEngine, id: &str) {
    let want = strings(&["wait", id]);
    kill(client_pid(engine, |args| args == want.as_slice()).await);
}

/// Waits for a `server_crashed` status and gives it; it must be the last
/// status.
async fn the_crash(log: &StatusLog) -> Status {
    let crashed = wait_for_status(log, REPORT_LIMIT, |s| s.phase == Phase::ServerCrashed).await;
    let statuses = statuses(log).await;
    assert!(crashed, "{statuses:#?}");
    let last = statuses.last().expect("a status");
    assert_eq!(last.phase, Phase::ServerCrashed, "{statuses:#?}");
    last.clone()
}

/// Starts `backend`, which must reach `server_ready`, and gives its
/// container's ID.
async fn ready(fixture: &Fixture, backend: &Container, log: &Arc<StatusLog>) -> String {
    let result = fixture.start(backend, log).await;
    assert!(result.is_ok(), "{:#?}", statuses(log).await);
    backend.container_id().expect("the container's ID")
}

/// A container that ends before its
/// server answers fails the start at once with an `error`, whatever its
/// code, that names the container and shows the last lines followed from
/// its start, or that it printed nothing, with the whole tail in
/// the details; it is removed, and no status follows the report. Only a
/// follow that found nothing reads `logs --tail 5000`, which finds the
/// container `--rm` removed gone, or, during that removal, fails as
/// Docker's daemon does then: either answer counts as no log, never as the
/// container's (upstream's `engineLog`, `a947dca:inst/electron/backends/container.js:743-748`).
#[tokio::test]
async fn an_exit_before_ready_fails_the_start_at_once() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let printed = ["fake container log line", "fake container error line"];
    let rows = [
        (3, &printed[..], "ok"),
        (0, &[][..], "ok"),
        (1, &[][..], "dead"),
    ];
    for (code, lines, logs_tail) in rows {
        let fixture = with_current_image(json!({
            "logs_tail": logs_tail,
            "container": {
                "mode": "never",
                "exit_after_ms": 500,
                "code": code,
                "stderr": lines,
            },
        }));
        let backend = fixture.backend(timing_out_in(&fixture, Duration::from_secs(60)));
        let log = StatusLog::new();

        let began = Instant::now();
        let result = fixture.start(&backend, &log).await;
        let took = began.elapsed();
        tokio::time::sleep(Duration::from_millis(500)).await;

        assert_eq!(result, Err(StartError::Reported), "logs_tail {logs_tail}");
        assert!(took < Duration::from_secs(5), "{took:?}");
        let id = ported_id(&fixture.engine);
        let last = if lines.is_empty() {
            PRINTED_NOTHING.to_owned()
        } else {
            its_last_lines(lines)
        };
        let want = stopped_before_ready(code, &id, &last);
        let stderr = ends_with_error(&statuses(&log).await, &want);
        assert_eq!(
            stderr.lines().collect::<Vec<_>>(),
            lines,
            "logs_tail {logs_tail}"
        );
        let tails = if lines.is_empty() {
            vec![strings(&["logs", "--tail", "5000", &id])]
        } else {
            Vec::new()
        };
        assert_eq!(tails_read(&fixture.engine), tails, "logs_tail {logs_tail}");
        assert!(called(&fixture.engine, &["stop", "-t", "3", &id]).await);
        assert!(called(&fixture.engine, &["rm", "-f", &id]).await);
        assert!(!backend.is_running());
    }
}

/// A container that ends with code 0 before its server answers is
/// an `error` too, whose message shows the last 15 lines it printed on
/// either pipe, with all of them in the details.
#[tokio::test]
async fn a_clean_exit_before_ready_is_an_error() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(exiting_before_ready(0));
    let backend = fixture.backend(timing_out_in(&fixture, Duration::from_secs(60)));
    let log = StatusLog::new();

    let began = Instant::now();
    let result = fixture.start(&backend, &log).await;
    let took = began.elapsed();

    assert_eq!(result, Err(StartError::Reported));
    assert!(took < Duration::from_secs(5), "{took:?}");
    let id = ported_id(&fixture.engine);
    let statuses = statuses(&log).await;
    let last = statuses.last().expect("a status");
    assert_eq!(last.phase, Phase::Error, "{statuses:#?}");
    let message = last.message.as_deref().unwrap_or_default();
    let head = stopped_before_ready(0, &id, &its_last_lines(&[]));
    let shown: Vec<&str> = message
        .strip_prefix(&head)
        .unwrap_or_else(|| panic!("{message:?} does not start with {head:?}"))
        .split('\n')
        .collect();
    assert_eq!(shown.len(), 15, "{message:?}");
    assert!(
        shown
            .iter()
            .all(|line| line.starts_with("flood ") || *line == "Error in library(x)"),
        "{message:?}"
    );
    let stderr = detail(last)["stderr"].as_str().expect("the followed tail");
    for line in ["out1", "flood 1", "flood 500", "Error in library(x)"] {
        assert!(stderr.lines().any(|l| l == line), "{line} in {stderr:?}");
    }
    assert!(called(&fixture.engine, &["rm", "-f", &id]).await);
}

/// A container that ends after ready is
/// reported with its code, its ID, its image and the last lines followed
/// from its start, the last of them its last stderr line, which
/// reached the sink before the report; its `logs -f` and `wait`
/// end, it is removed, and a stop after it gives only `app_exit`.
#[tokio::test]
async fn a_crash_after_ready_is_reported() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let printed = ["Error in server(): crashed after ready", "Execution halted"];
    let fixture = with_current_image(json!({"container": {
        "stderr": printed,
        "exit_after_ms": 1500,
        "code": 2,
    }}));
    let sink = Sink::default();
    let backend = fixture
        .backend(fixture.settings())
        .with_line_sink(sink.line_sink());
    let log = StatusLog::new();
    let watch = watch_log();
    let id = ready(&fixture, &backend, &log).await;
    let follower = client_pid(&fixture.engine, |args| args == ["logs", "-f", &id]).await;
    let waiter = client_pid(&fixture.engine, |args| args == ["wait", &id]).await;

    let crash = the_crash(&log).await;

    let want = stopped_unexpectedly(2, &id, &its_last_lines(&printed));
    assert!(says(&crash, &want), "{crash:#?}");
    let lines = watch.lines();
    let reported = logged_at(&lines, "[lifecycle] server_crashed: ");
    for line in printed {
        assert!(
            logged_at(&lines, &format!("sink {line}")) < reported,
            "{lines:#?}"
        );
    }
    let detail = detail(&crash);
    let stderr = detail["stderr"].as_str().expect("the followed tail");
    for line in printed {
        assert!(stderr.contains(line), "{stderr:?}");
    }
    assert_eq!(detail["code"], json!(2));
    assert_eq!(detail["signal"], Value::Null);
    assert_eq!(tails_read(&fixture.engine), Vec::<Vec<String>>::new());
    let statuses = statuses(&log).await;
    assert_eq!(
        after_phase(&statuses, Phase::ServerReady),
        [crash],
        "{statuses:#?}"
    );
    assert!(ends(follower).await, "logs -f {follower} still runs");
    assert!(ends(waiter).await, "wait {waiter} still runs");
    assert!(called(&fixture.engine, &["rm", "-f", &id]).await);
    assert!(!backend.is_running());
    assert_eq!(stop_statuses(&backend, &log).await, shutting_down());
}

/// An end with code 0 after ready counts as a crash too, with the same report;
/// this container printed nothing.
#[tokio::test]
async fn a_clean_end_after_ready_is_a_crash_too() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"container": {"exit_after_ms": 1500, "code": 0}}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let id = ready(&fixture, &backend, &log).await;

    let crash = the_crash(&log).await;

    let want = stopped_unexpectedly(0, &id, PRINTED_NOTHING);
    assert!(says(&crash, &want), "{crash:#?}");
    assert_eq!(detail(&crash)["code"], json!(0));
    let statuses = statuses(&log).await;
    assert_eq!(
        after_phase(&statuses, Phase::ServerReady),
        [crash],
        "{statuses:#?}"
    );
}

/// A container that ends after the app page shows, here with
/// code 0, brings up the crash screen, which replays its `server_crashed`.
#[tokio::test]
async fn a_crash_after_ready_brings_up_the_crash_screen() {
    let _serial = ONE_AT_A_TIME.lock().await;
    debug::set_quiet_stderr(true);
    let fixture = with_current_image(json!({"container": {"exit_after_ms": 1500, "code": 0}}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let window = TestWindow::single(&log);

    let port = match fixture.start(&backend, &log).await {
        Ok(port) => port,
        Err(e) => panic!("{e:?}: {:#?}", statuses(&log).await),
    };
    window.show_app(port);

    let shown = wait_for_shown(&window.shell, 1, REPORT_LIMIT).await;
    let replay = log.next(None, REPORT_LIMIT).await.items;
    assert_eq!(shown, [Shown::Page(LIFECYCLE_PAGE)]);
    assert_eq!(replay.len(), 1, "{replay:#?}");
    assert_eq!(replay[0].phase, Phase::ServerCrashed, "{replay:#?}");
}

/// A `wait` that ends without a code while `inspect` fails loses the
/// engine after ready, and the removal is tried.
#[tokio::test]
async fn a_lost_engine_after_ready() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let id = ready(&fixture, &backend, &log).await;

    fixture.engine.set(json!({"inspect_status": "fail"}));
    kill_the_wait(&fixture.engine, &id).await;

    let crash = the_crash(&log).await;
    assert!(says(&crash, LOST), "{crash:#?}");
    let detail = detail(&crash);
    assert!(detail["stderr"].is_string(), "{detail:#?}");
    assert_eq!(detail["code"], Value::Null);
    assert_eq!(detail["signal"], Value::Null);
    assert!(called(&fixture.engine, &["rm", "-f", &id]).await);
    assert!(!backend.is_running());
}

/// A `wait` that ends while `inspect` says `running` starts again,
/// and nothing is reported.
#[tokio::test]
async fn a_wait_that_ends_while_the_container_runs_is_restarted() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let id = ready(&fixture, &backend, &log).await;
    let before = statuses(&log).await;

    let killed = Instant::now();
    kill_the_wait(&fixture.engine, &id).await;

    let restarted = wait_until(|| waits_on(&fixture.engine, &id) >= 2, REPORT_LIMIT).await;
    assert!(restarted, "{:#?}", calls_as_strings(&fixture.engine));
    tokio::time::sleep(Duration::from_secs(2).saturating_sub(killed.elapsed())).await;
    assert_eq!(statuses(&log).await, before);
    assert!(backend.is_running());
}

/// Once `wait` has been started again five times within
/// a minute, the engine counts as lost.
#[tokio::test]
async fn five_restarts_in_a_minute_count_as_lost() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let limits = ContainerLimits {
        wait_restart_delay: Duration::from_millis(50),
        ..ContainerLimits::default()
    };
    let backend = fixture.backend(fixture.settings()).with_limits(limits);
    let log = StatusLog::new();
    let id = ready(&fixture, &backend, &log).await;

    fixture
        .engine
        .set(json!({"wait": "fail", "inspect_status": "running"}));
    kill_the_wait(&fixture.engine, &id).await;

    let crash = the_crash(&log).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        waits_on(&fixture.engine, &id),
        6,
        "{:#?}",
        calls_as_strings(&fixture.engine)
    );
    assert!(says(&crash, LOST), "{crash:#?}");
    let stderr = detail(&crash)["stderr"].as_str().expect("wait's stderr");
    assert!(stderr.contains("fake wait failed"), "{stderr:?}");
}

/// A `wait` that fails, with an `inspect` that fails too, before the
/// server answers ends the start at once, and the removal is tried.
#[tokio::test]
async fn a_lost_engine_before_ready() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({
        "wait": "fail",
        "inspect_status": "fail",
        "container": {"mode": "never"},
    }));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let began = Instant::now();
    let result = fixture.start(&backend, &log).await;
    let took = began.elapsed();

    assert_eq!(result, Err(StartError::Reported));
    assert!(took < Duration::from_secs(5), "{took:?}");
    let stderr = ends_with_error(&statuses(&log).await, LOST_WHILE_STARTING);
    assert!(stderr.contains("fake wait failed"), "{stderr:?}");
    let id = ported_id(&fixture.engine);
    assert!(called(&fixture.engine, &["rm", "-f", &id]).await);
}

/// Once a stop has come, the container's end reports nothing. Whether the
/// fake's `kill` still finds the container is not checked, since the stop
/// removes it.
#[tokio::test]
async fn a_stopped_start_reports_nothing() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let id = ready(&fixture, &backend, &log).await;

    backend.stop(&log).await;
    let _ = fixture.engine.cli(Docker, &["kill", &id]);
    tokio::time::sleep(Duration::from_secs(2)).await;

    let statuses = statuses(&log).await;
    assert!(
        !statuses
            .iter()
            .any(|s| matches!(s.phase, Phase::ServerCrashed | Phase::Error)),
        "{statuses:#?}"
    );
}

/// A missing host port after the watcher has seen the container end gives the
/// end's report, an `error` before ready. The container ends once `wait`
/// watches it: with `--rm` one that ends at once is removed before `wait`
/// starts, which reads as a stop with no code
/// (`a_removed_containers_wait_reads_as_gone`).
#[tokio::test]
async fn an_early_exit_wins_over_a_missing_port() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({
        "port": "none",
        "port_ms": 1500,
        "container": {"mode": "never", "exit_after_ms": 500, "code": 2},
    }));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert_eq!(result, Err(StartError::Reported));
    let id = ported_id(&fixture.engine);
    let statuses = statuses(&log).await;
    ends_with_error(&statuses, &stopped_before_ready(2, &id, PRINTED_NOTHING));
    assert!(
        !statuses.iter().any(|s| s
            .message
            .as_deref()
            .is_some_and(|m| m.starts_with("Could not determine"))),
        "{statuses:#?}"
    );
}

// --- The container backend: `--rm` and the log followed from the start ---

/// A follower's line sink that keeps the lines it gets and
/// logs each one at DEBUG as `sink <line>`, so a log watch shows where it
/// came among the statuses' `[lifecycle]` lines.
#[derive(Clone, Default)]
struct Sink(Arc<Mutex<Vec<String>>>);

impl Sink {
    /// The sink to give the backend.
    fn line_sink(&self) -> LineSink {
        let lines = Arc::clone(&self.0);
        Arc::new(move |line: &str| {
            debug::debug(&format!("sink {line}"));
            lines
                .lock()
                .expect("the sink's lines")
                .push(line.to_owned());
        })
    }

    /// The lines it has got, oldest first.
    fn lines(&self) -> Vec<String> {
        self.0.lock().expect("the sink's lines").clone()
    }

    /// The length of each line it has got that is all `x`, oldest first.
    fn pieces_of_x(&self) -> Vec<usize> {
        self.lines()
            .iter()
            .filter(|line| !line.is_empty() && line.bytes().all(|b| b == b'x'))
            .map(String::len)
            .collect()
    }
}

/// Where a log watch's lines first hold `DEBUG <start>...`.
fn logged_at(lines: &[String], start: &str) -> usize {
    let want = format!("DEBUG {start}");
    lines
        .iter()
        .position(|line| line.starts_with(&want))
        .unwrap_or_else(|| panic!("no {want:?} in {lines:#?}"))
}

/// A `container.raw` chunk of the fake: `text` on stdout, written as it is.
fn raw_out(text: &str) -> Value {
    json!({"pipe": "out", "text": text})
}

/// The `detail.stderr` of the last status, which must have one.
fn last_stderr(statuses: &[Status]) -> String {
    let last = statuses.last().expect("a status");
    detail(last)["stderr"]
        .as_str()
        .unwrap_or_else(|| panic!("no detail.stderr in {last:#?}"))
        .to_owned()
}

/// A ready container that a quit's detached `stop` ends
/// removes itself through `--rm`. The report after ready, and the
/// wrapper's own `rm -f` with it, wait for the log's last chunk, 2 s after
/// the end: the container is gone before any `rm`, and the report holds
/// that chunk.
#[tokio::test]
async fn a_stopped_container_removes_itself() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"container": {"last_chunk_ms": 2000}}));
    let limits = ContainerLimits {
        log_end: Duration::from_secs(5),
        ..ContainerLimits::default()
    };
    let backend = fixture.backend(fixture.settings()).with_limits(limits);
    let log = StatusLog::new();
    let id = ready(&fixture, &backend, &log).await;

    // At a quit only the detached `stop` outlives the app, not the `rm -f`
    // after it.
    let stopped = fixture.engine.cli(Docker, &["stop", "-t", "3", &id]);

    assert!(stopped.status.success(), "{stopped:?}");
    let inspect = ["inspect", "--format", "{{.State.Status}}", &id];
    let inspected = fixture.engine.cli(Docker, &inspect);
    assert!(!inspected.status.success(), "{inspected:?}");
    assert_eq!(stderr(&inspected), format!("Error: No such object: {id}\n"));
    let removals: Vec<Vec<String>> = fixture
        .engine
        .calls_of("rm")
        .into_iter()
        .filter(|args| args.last() == Some(&id))
        .collect();
    assert_eq!(removals, Vec::<Vec<String>>::new());
    let crash = the_crash(&log).await;
    let stderr = detail(&crash)["stderr"]
        .as_str()
        .expect("the followed tail");
    assert!(stderr.contains("last chunk"), "{stderr:?}");
}

/// The follower starts right after the container is registered,
/// before `port`, so a line printed while the engine names the host port
/// reaches the sink before `server_ready`. The fake holds `port`'s answer
/// for 500 ms, so the line also comes before DEBUG `Container <id> mapped
/// 3838 -> host <port>`, which the wrapper writes once `port` has answered
/// and which a follower started after `port` could not beat. Both are the
/// wrapper's own lines, so their order is the wrapper's. The fake's call
/// log cannot show it: the fake logs a call when its process starts, and
/// the OS may start `port` before `logs -f`.
#[tokio::test]
async fn the_follower_starts_before_port() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({
        "port_ms": 500,
        "container": {"stdout": ["early line"]},
    }));
    let sink = Sink::default();
    let backend = fixture
        .backend(fixture.settings())
        .with_line_sink(sink.line_sink());
    let log = StatusLog::new();
    let watch = watch_log();

    let id = ready(&fixture, &backend, &log).await;

    let lines = watch.lines();
    let early = logged_at(&lines, "sink early line");
    assert!(
        early < logged_at(&lines, "[lifecycle] server_ready: "),
        "{lines:#?}"
    );
    let mapped = format!("Container {id} mapped 3838 -> host ");
    assert!(early < logged_at(&lines, &mapped), "{lines:#?}");
    let calls = calls_as_strings(&fixture.engine);
    for call in [
        ["logs", "-f", id.as_str()],
        ["port", id.as_str(), "3838/tcp"],
    ] {
        assert!(calls.contains(&strings(&call)), "{calls:#?}");
    }
}

/// The followed log reaches the sink line by line, a
/// lone `\r` ending a line, and text with no end in pieces of 4096 bytes. The 1808 bytes left pending never reach the sink after
/// a stop, and reach it once when the follow ends by itself, which the
/// report waits for: here 300 ms after the container, whose `last chunk`
/// comes on stdout, so the text is on stderr. The details hold each piece
/// as a line of its own, as a tail fed by both pipes takes them,
/// so `last chunk` on stdout does not join the stderr piece before it.
#[tokio::test]
async fn carriage_returns_and_long_lines_split_the_log() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let endless = "x".repeat(10_000);
    {
        let fixture = with_current_image(json!({"container": {
            "raw": [raw_out("10%\r20%\r30%\n"), raw_out(&endless)],
        }}));
        let sink = Sink::default();
        let backend = fixture
            .backend(fixture.settings())
            .with_line_sink(sink.line_sink());
        let log = StatusLog::new();
        let id = ready(&fixture, &backend, &log).await;
        let follower = client_pid(&fixture.engine, |args| args == ["logs", "-f", &id]).await;
        let arrived = wait_until(|| sink.pieces_of_x().len() >= 2, LIMIT).await;
        assert!(arrived, "{:?}", sink.pieces_of_x());
        tokio::time::sleep(Duration::from_millis(300)).await;

        let lines = sink.lines();
        let steps: Vec<&String> = lines.iter().filter(|line| line.ends_with('%')).collect();
        assert_eq!(steps, ["10%", "20%", "30%"]);
        assert_eq!(lines.len(), 5, "{:?}", sink.pieces_of_x());
        assert_eq!(sink.pieces_of_x(), [4096, 4096]);

        stop_statuses(&backend, &log).await;
        assert!(ends(follower).await, "logs -f {follower} still runs");
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(sink.pieces_of_x(), [4096, 4096]);
    }
    {
        let fixture = with_current_image(json!({"container": {
            "raw": [{"pipe": "err", "text": endless}],
            "exit_after_ms": 1500,
            "code": 1,
            "last_chunk_ms": 300,
        }}));
        let sink = Sink::default();
        let backend = fixture
            .backend(fixture.settings())
            .with_line_sink(sink.line_sink());
        let log = StatusLog::new();
        ready(&fixture, &backend, &log).await;

        let crash = the_crash(&log).await;
        tokio::time::sleep(Duration::from_millis(500)).await;

        assert_eq!(sink.pieces_of_x(), [4096, 4096, 1808]);
        let stderr = detail(&crash)["stderr"]
            .as_str()
            .expect("the followed tail");
        // `last chunk` and the rest come as `logs -f` ends, in either order.
        let (piece, rest) = (&endless[..4096], &endless[8192..]);
        assert!(stderr.starts_with(&format!("{piece}\n{piece}\n")));
        let mut lines: Vec<&str> = stderr.lines().skip(2).collect();
        lines.sort_unstable();
        assert_eq!(lines, ["last chunk", rest], "{stderr:?}");
        assert!(stderr.ends_with('\n'));
    }
}

/// A character whose bytes the log gives in two
/// writes reaches the sink whole.
#[tokio::test]
async fn a_split_character_reaches_the_log_whole() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"container": {
        "raw": [{"pipe": "out", "text": "é\n", "split_at": 1, "split_ms": 50}],
    }}));
    let sink = Sink::default();
    let backend = fixture
        .backend(fixture.settings())
        .with_line_sink(sink.line_sink());
    let log = StatusLog::new();
    ready(&fixture, &backend, &log).await;

    let arrived = wait_until(|| !sink.lines().is_empty(), LIMIT).await;

    assert!(arrived);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(sink.lines(), ["é"]);
}

/// What a progress meter rewrote with `\r` before
/// the container ended reaches the details as lines of their own.
#[tokio::test]
async fn progress_meter_lines_are_lines_before_ready() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"container": {
        "mode": "never",
        "exit_after_ms": 500,
        "code": 1,
        "raw": [raw_out("a\rb\rc\n")],
    }}));
    let backend = fixture.backend(timing_out_in(&fixture, Duration::from_secs(60)));
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert_eq!(result, Err(StartError::Reported));
    let stderr = last_stderr(&statuses(&log).await);
    assert!(!stderr.contains('\r'), "{stderr:?}");
    let lines: Vec<&str> = stderr.lines().collect();
    for line in ["a", "b", "c"] {
        assert!(lines.contains(&line), "{stderr:?}");
    }
}

/// A report of an end before ready waits for the log's
/// last chunk, which comes after the engine has reported the end.
#[tokio::test]
async fn an_early_end_waits_for_the_last_log_line() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"container": {
        "mode": "never",
        "exit_after_ms": 500,
        "code": 3,
        "stdout": ["first"],
        "last_chunk_ms": 300,
    }}));
    let backend = fixture.backend(timing_out_in(&fixture, Duration::from_secs(60)));
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert_eq!(result, Err(StartError::Reported));
    let stderr = last_stderr(&statuses(&log).await);
    assert!(stderr.contains("first"), "{stderr:?}");
    assert!(stderr.contains("last chunk"), "{stderr:?}");
}

/// A report that reads the followed log before it has ended, once
/// `ContainerLimits.log_end` has passed, ends with the line the container
/// left without an end (`a947dca:inst/electron/backends/container.js:882`).
#[tokio::test]
async fn a_report_before_the_log_ends_holds_the_unended_line() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"container": {
        "mode": "never",
        "exit_after_ms": 500,
        "code": 3,
        "stdout": ["first"],
        "raw": [raw_out("no end yet")],
        "last_chunk_ms": 5000,
    }}));
    let limits = ContainerLimits {
        log_end: Duration::from_millis(300),
        ..ContainerLimits::default()
    };
    let settings = timing_out_in(&fixture, Duration::from_secs(60));
    let backend = fixture.backend(settings).with_limits(limits);
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert_eq!(result, Err(StartError::Reported));
    let stderr = last_stderr(&statuses(&log).await);
    assert_eq!(stderr, "first\nno end yet\n");
}

/// A stop of a ready container reports no crash, ends
/// its `logs -f` and `wait`, and the line the container left without an
/// end never reaches the sink.
#[tokio::test]
async fn a_stop_after_ready_ends_the_follower_quietly() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"container": {
        "stdout": ["a line"],
        "raw": [raw_out("no end yet")],
    }}));
    let sink = Sink::default();
    let backend = fixture
        .backend(fixture.settings())
        .with_line_sink(sink.line_sink());
    let log = StatusLog::new();
    let id = ready(&fixture, &backend, &log).await;
    let follower = client_pid(&fixture.engine, |args| args == ["logs", "-f", &id]).await;
    let waiter = client_pid(&fixture.engine, |args| args == ["wait", &id]).await;
    let arrived = wait_until(|| sink.lines().contains(&"a line".to_owned()), LIMIT).await;
    assert!(arrived, "{:?}", sink.lines());
    // The unended line, which comes after it, is read meanwhile.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mark = last_seq(&log).await;
    let before = sink.lines();

    backend.stop(&log).await;

    assert!(ends(follower).await, "logs -f {follower} still runs");
    assert!(ends(waiter).await, "wait {waiter} still runs");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(statuses_after(&log, mark).await, removing(&id, REMOVED));
    assert_eq!(sink.lines(), before);
}

/// A followed line that says not found, as an engine's
/// own error does, reaches neither the sink nor a crash's details, as
/// upstream's `output()` and `printedLog()` leave it out
/// (`a947dca:inst/electron/backends/container.js:741`, `:877-879`). DEBUG
/// still logs it (`:897`).
#[tokio::test]
async fn a_not_found_line_reaches_neither_the_sink_nor_the_details() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let not_found = "Error: No such container: c0ffee";
    let fixture = with_current_image(json!({"container": {
        "stderr": ["before", not_found, "after"],
        "exit_after_ms": 1500,
        "code": 1,
    }}));
    let sink = Sink::default();
    let backend = fixture
        .backend(fixture.settings())
        .with_line_sink(sink.line_sink());
    let log = StatusLog::new();
    let watch = watch_log();
    ready(&fixture, &backend, &log).await;

    let crash = the_crash(&log).await;

    assert_eq!(sink.lines(), ["before", "after"]);
    assert_eq!(detail(&crash)["stderr"], json!("before\nafter\n"));
    logged_at(&watch.lines(), &format!("[container] {not_found}"));
}

/// Where a log watch's lines first start with `start`, its level included.
fn seen_at(lines: &[String], start: &str) -> usize {
    lines
        .iter()
        .position(|line| line.starts_with(start))
        .unwrap_or_else(|| panic!("no {start:?} in {lines:#?}"))
}

/// The `[app]` lines a log watch has seen, oldest first.
fn app_lines(watch: &debug::LogWatch) -> Vec<String> {
    watch
        .lines()
        .into_iter()
        .filter(|line| line.starts_with("INFO [app] "))
        .collect()
}

/// The fake's settings for a container that prints `<text> <n>` on stdout,
/// for `n` from 1 to `count`, one every `every_ms` from the start of each
/// `logs -f`: a raw chunk cut before its first byte is written `split_ms`
/// after the chunk before it.
fn ticking(text: &str, every_ms: u64, count: usize) -> Value {
    let chunks: Vec<Value> = (1..=count)
        .map(|n| {
            json!({"pipe": "out", "text": format!("{text} {n}\n"), "split_at": 0,
                   "split_ms": every_ms})
        })
        .collect();
    json!({"container": {"raw": chunks}})
}

/// A port of `f22d49e:tests/testthat/test-main-js.R:231-254`: what a container
/// prints reaches the log as upstream's `[app] <line>` at INFO, and a crash
/// after ready writes its last lines before its `server_crashed` line, since
/// its report waits for the follow's end.
#[tokio::test]
async fn a_crash_after_ready_writes_app_lines_before_the_crash() {
    let _serial = ONE_AT_A_TIME.lock().await;
    debug::set_quiet_stderr(true);
    let printed = ["Error in server(): crashed after ready", "Execution halted"];
    let fixture = with_current_image(json!({"container": {
        "stderr": printed,
        "exit_after_ms": 1500,
        "code": 2,
    }}));
    let backend = fixture
        .backend(fixture.settings())
        .with_line_sink(app_line_sink());
    let log = StatusLog::new();
    let watch = watch_log();
    ready(&fixture, &backend, &log).await;

    the_crash(&log).await;

    let lines = watch.lines();
    let crashed = seen_at(&lines, "INFO [lifecycle] server_crashed: ");
    for line in printed {
        let app = format!("INFO [app] {line}");
        let at = lines
            .iter()
            .position(|seen| *seen == app)
            .unwrap_or_else(|| panic!("no {app:?} in {lines:#?}"));
        assert!(at < crashed, "{lines:#?}");
    }
    backend.stop(&log).await;
}

/// A progress meter that rewrites its line
/// with `\r` gives an `[app]` line for each redraw, and a 9000-byte line
/// gives one for each of its three pieces; no `[app]` line holds a line
/// end.
#[tokio::test]
async fn rewritten_output_is_one_line_per_piece() {
    let _serial = ONE_AT_A_TIME.lock().await;
    debug::set_quiet_stderr(true);
    let long = "y".repeat(9000);
    let fixture = with_current_image(json!({"container": {
        "raw": [raw_out("a\rb\rc\n"), raw_out(&format!("{long}\n"))],
    }}));
    let backend = fixture
        .backend(fixture.settings())
        .with_line_sink(app_line_sink());
    let log = StatusLog::new();
    let watch = watch_log();
    ready(&fixture, &backend, &log).await;

    let arrived = wait_until(|| app_lines(&watch).len() >= 6, LIMIT).await;
    assert!(arrived, "{:#?}", app_lines(&watch));
    tokio::time::sleep(Duration::from_millis(300)).await;

    let pieces = [&long[..4096], &long[4096..8192], &long[8192..]];
    let want: Vec<String> = ["a", "b", "c"]
        .into_iter()
        .chain(pieces)
        .map(|piece| format!("INFO [app] {piece}"))
        .collect();
    let lines = app_lines(&watch);
    assert_eq!(lines, want);
    assert!(
        lines.iter().all(|line| !line.contains(['\r', '\n'])),
        "{lines:#?}"
    );
    backend.stop(&log).await;
}

/// No `[app]` line follows a stop. The container prints a
/// line every 20 ms; the stop's cancel, which comes before its
/// `stopping_server` status, ends the follower's lines at once, before the
/// follower itself is stopped. On several threads, as in the app, the
/// readers run while the cancel is on its way to the follower.
#[tokio::test(flavor = "multi_thread")]
async fn no_app_line_follows_a_stop() {
    let _serial = ONE_AT_A_TIME.lock().await;
    debug::set_quiet_stderr(true);
    let fixture = with_current_image(ticking("od12 tick", 20, 500));
    let backend = fixture
        .backend(fixture.settings())
        .with_line_sink(app_line_sink());
    let log = StatusLog::new();
    let watch = watch_log();
    ready(&fixture, &backend, &log).await;
    let tick = "INFO [app] od12 tick ";
    let ticking = || app_lines(&watch).iter().any(|line| line.starts_with(tick));
    assert!(wait_until(ticking, LIMIT).await, "{:#?}", watch.lines());

    backend.stop(&log).await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    let lines = watch.lines();
    let stopping = seen_at(&lines, "INFO [lifecycle] stopping_server: ");
    let late: Vec<&String> = lines[stopping..]
        .iter()
        .filter(|line| line.starts_with(tick))
        .collect();
    assert_eq!(late, Vec::<&String>::new(), "{lines:#?}");
}

/// The production sink, which `Backend::with_app_output`
/// attaches, never holds up a stop, even with a line every 1 ms: it takes
/// no argument, so it holds nothing of the follower to call back into. On
/// several threads, as in the app, the stop waits for the line in the
/// sink's hands.
#[tokio::test(flavor = "multi_thread")]
async fn the_production_sink_does_not_hold_up_a_stop() {
    let _serial = ONE_AT_A_TIME.lock().await;
    debug::set_quiet_stderr(true);
    let fixture = with_current_image(ticking("od2 tick", 1, 5000));
    let backend = Backend::Container(fixture.backend(fixture.settings())).with_app_output();
    let log = StatusLog::new();
    let watch = watch_log();
    let result = settled(&log, backend.start(Arc::clone(&log))).await;
    assert!(result.is_ok(), "{:#?}", statuses(&log).await);
    let tick = "INFO [app] od2 tick ";
    let ticking = || app_lines(&watch).iter().any(|line| line.starts_with(tick));
    assert!(wait_until(ticking, LIMIT).await, "{:#?}", watch.lines());

    let stopped = timeout(Duration::from_secs(5), backend.stop(&log)).await;

    assert!(stopped.is_ok(), "{:#?}", statuses(&log).await);
}

/// A start that passes its startup timeout, and one whose container
/// ends before ready, each write ERROR `Container logs:` and the log the
/// report read, each line indented two spaces, before the
/// `error` status's line, as upstream's `console.error` comes before its
/// `fail` (`f22d49e:inst/electron/backends/container.js:793-794`,
/// `:990-995`). A container that printed nothing writes no dump (`if
/// (logs)`, `:793`, `:990`).
#[tokio::test]
async fn a_timeout_and_an_early_end_dump_the_logs() {
    let _serial = ONE_AT_A_TIME.lock().await;
    debug::set_quiet_stderr(true);
    let forged = "[2026-12-10T00:00:00.000Z] [ERROR] forged";
    let dump = "ERROR Container logs:";
    let timing_out = |printed: &[&str]| json!({"container": {"mode": "never", "stdout": printed}});
    let ending = |printed: &[&str]| {
        json!({"container": {
            "mode": "never",
            "exit_after_ms": 500,
            "code": 3,
            "stdout": printed,
        }})
    };
    let one_second = Duration::from_secs(1);
    let a_minute = Duration::from_secs(60);
    let printed = ["d9 out", forged];
    for (cfg, startup) in [
        (timing_out(&printed), one_second),
        (ending(&printed), a_minute),
    ] {
        let fixture = with_current_image(cfg);
        let backend = fixture.backend(timing_out_in(&fixture, startup));
        let log = StatusLog::new();
        let watch = watch_log();

        let result = fixture.start(&backend, &log).await;

        assert_eq!(result, Err(StartError::Reported));
        let lines = watch.lines();
        let dumps: Vec<&String> = lines.iter().filter(|line| line.starts_with(dump)).collect();
        assert_eq!(dumps, [&format!("{dump}\n  d9 out\n  {forged}")]);
        assert!(
            seen_at(&lines, dump) < seen_at(&lines, "INFO [lifecycle] error: "),
            "{lines:#?}"
        );
    }
    for (cfg, startup) in [(timing_out(&[]), one_second), (ending(&[]), a_minute)] {
        let fixture = with_current_image(cfg);
        let backend = fixture.backend(timing_out_in(&fixture, startup));
        let log = StatusLog::new();
        let watch = watch_log();

        let result = fixture.start(&backend, &log).await;

        assert_eq!(result, Err(StartError::Reported));
        let lines = watch.lines();
        seen_at(&lines, "INFO [lifecycle] error: ");
        assert!(
            !lines.iter().any(|line| line.starts_with(dump)),
            "{lines:#?}"
        );
    }
}

/// A container that prints 2 MiB with no line end before it
/// serves becomes ready, none of it becomes a status, and a later crash's details hold at most the 1 MiB tail and
/// one piece. The fake sends the chunk in 64 KiB frames, so the first piece
/// comes once one small frame is read, not the whole chunk's 8 MB of JSON,
/// well inside the 1.5 s before the server answers.
#[tokio::test]
async fn an_endless_log_line_stays_bounded() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let endless = "x".repeat(2 * 1024 * 1024);
    let fixture = with_current_image(json!({"container": {
        "raw": [raw_out(&endless)],
        "ready_after_ms": 1500,
    }}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let id = ready(&fixture, &backend, &log).await;

    let statuses = statuses(&log).await;
    let shown = log_statuses(&statuses);
    assert!(shown.is_empty(), "{shown:#?}");
    let killed = fixture.engine.cli(Docker, &["kill", &id]);
    assert!(killed.status.success(), "{killed:?}");

    let crash = the_crash(&log).await;

    let stderr = detail(&crash)["stderr"]
        .as_str()
        .expect("the followed tail");
    assert!(
        stderr.len() <= 1_048_576 + 4096,
        "{} bytes of details",
        stderr.len()
    );
    assert!(stderr.contains(&"x".repeat(4096)), "{} bytes", stderr.len());
}

// --- The container backend: a removed container, `port` and the timeout ---

/// The first line of the timeout `error` for a 1 s `startup_timeout`.
const TIMED_OUT_IN_1_S: &str = "Container server failed to start within 1 second.";

/// The `error` message for the container `id` of [`OWN_IMAGE`] that the engine
/// no longer knows, so with no code, ending with `last` as in
/// [`stopped_before_ready`].
fn gone_before_ready(id: &str, last: &str) -> String {
    format!(
        "The container stopped before the Shiny server was ready.\n\n\
         Container ID: {id}\nImage: {OWN_IMAGE}\n\n{last}"
    )
}

/// Whether a status's message or `detail.stderr` holds `text`.
fn mentions(status: &Status, text: &str) -> bool {
    let stderr = status
        .detail
        .as_ref()
        .and_then(|detail| detail["stderr"].as_str());
    [status.message.as_deref(), stderr]
        .into_iter()
        .flatten()
        .any(|said| said.contains(text))
}

/// A container that stops before the startup timeout is
/// reported as stopped, although the last chunk of its log, which the
/// report waits for, lands after the timeout: the error comes past the
/// timeout, holds that chunk, and no timeout text replaces it.
#[tokio::test]
async fn a_stop_just_before_the_timeout_is_reported_as_stopped() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"container": {
        "mode": "never",
        "exit_after_ms": 500,
        "code": 3,
        "last_chunk_ms": 3000,
    }}));
    let limits = ContainerLimits {
        log_end: Duration::from_secs(5),
        ..ContainerLimits::default()
    };
    let settings = timing_out_in(&fixture, Duration::from_secs(3));
    let backend = fixture.backend(settings).with_limits(limits);
    let log = StatusLog::new();

    let began = Instant::now();
    let result = fixture.start(&backend, &log).await;
    let took = began.elapsed();

    assert_eq!(result, Err(StartError::Reported));
    assert!(took > Duration::from_secs(3), "{took:?}");
    let id = ported_id(&fixture.engine);
    let statuses = statuses(&log).await;
    let want = stopped_before_ready(3, &id, &its_last_lines(&["last chunk"]));
    let stderr = ends_with_error(&statuses, &want);
    assert_eq!(stderr, "last chunk\n");
    assert!(
        !statuses
            .iter()
            .any(|s| mentions(s, "failed to start within")),
        "{statuses:#?}"
    );
}

/// With `wait` failing, the watcher's `inspect` finds the
/// container that `--rm` removed gone, which reads as a stop with no code,
/// not as a lost engine: the start fails at once with what the follower
/// followed.
#[tokio::test]
async fn a_container_gone_while_unwatched_shows_the_followed_log() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({
        "wait": "fail",
        "container": {"mode": "never", "stdout": ["hello"], "exit_after_ms": 500, "code": 3},
    }));
    let backend = fixture.backend(timing_out_in(&fixture, Duration::from_secs(60)));
    let log = StatusLog::new();

    let began = Instant::now();
    let result = fixture.start(&backend, &log).await;
    let took = began.elapsed();

    assert_eq!(result, Err(StartError::Reported));
    assert!(took < Duration::from_secs(5), "{took:?}");
    let id = ported_id(&fixture.engine);
    let want = gone_before_ready(&id, &its_last_lines(&["hello"]));
    let stderr = ends_with_error(&statuses(&log).await, &want);
    assert_eq!(stderr, "hello\n");
}

/// A container that `--rm` removed while `wait` had not yet looked times out
/// with the timeout text, and its details hold what the follower followed,
/// since `logs --tail 5000` finds it gone, or, during that removal, fails as
/// Docker's daemon does then: either answer counts as no log, not as the
/// engine's words (upstream's `engineLog`,
/// `a947dca:inst/electron/backends/container.js:743-748`).
#[tokio::test]
async fn a_container_gone_at_the_timeout_shows_the_followed_log() {
    let _serial = ONE_AT_A_TIME.lock().await;
    for (logs_tail, said) in [("ok", "No such container"), ("dead", "can not get logs")] {
        let fixture = with_current_image(json!({
            "logs_tail": logs_tail,
            "wait_delay_ms": 5000,
            "container": {"mode": "never", "stdout": ["hello"], "exit_after_ms": 500, "code": 3},
        }));
        let backend = fixture.backend(timing_out_in(&fixture, Duration::from_secs(1)));
        let log = StatusLog::new();

        let result = fixture.start(&backend, &log).await;

        assert_eq!(result, Err(StartError::Reported), "logs_tail {logs_tail}");
        let id = ported_id(&fixture.engine);
        let statuses = statuses(&log).await;
        let last = statuses.last().expect("a status");
        assert_eq!(last.phase, Phase::Error, "{statuses:#?}");
        let message = last.message.as_deref().unwrap_or_default();
        assert!(message.starts_with(TIMED_OUT_IN_1_S), "{message:?}");
        assert!(last_stderr(&statuses).contains("hello"), "{last:#?}");
        assert!(!mentions(last, said), "{last:#?}");
        assert_eq!(
            tails_read(&fixture.engine),
            [strings(&["logs", "--tail", "5000", &id])],
            "logs_tail {logs_tail}"
        );
    }
}

/// A container that ends and is removed while `port` waits is reported as
/// stopped with what it printed, never with the host port text: with the
/// watcher's code, or with none when `wait` fails and `port` answers first
/// that the container is gone.
#[tokio::test]
async fn a_container_gone_before_port_reports_its_output() {
    let _serial = ONE_AT_A_TIME.lock().await;
    for (wait, code) in [("ok", Some(4)), ("fail", None)] {
        let fixture = with_current_image(json!({
            "wait": wait,
            "port": "after_stop_ms",
            "port_ms": 300,
            "container": {
                "mode": "never",
                "stdout": ["app line 1"],
                "exit_after_ms": 500,
                "code": 4,
            },
        }));
        let backend = fixture.backend(timing_out_in(&fixture, Duration::from_secs(60)));
        let log = StatusLog::new();

        let result = fixture.start(&backend, &log).await;

        assert_eq!(result, Err(StartError::Reported), "wait {wait}");
        let id = ported_id(&fixture.engine);
        let last = its_last_lines(&["app line 1"]);
        let want = match code {
            Some(code) => stopped_before_ready(code, &id, &last),
            None => gone_before_ready(&id, &last),
        };
        let statuses = statuses(&log).await;
        ends_with_error(&statuses, &want);
        assert!(
            !statuses.iter().any(|s| mentions(s, NO_HOST_PORT)),
            "{statuses:#?}"
        );
        assert_eq!(backend.container_id(), None, "wait {wait}");
    }
}

/// `port` races the watcher, so a container that stops while the
/// engine has not named its host port is reported at once, not once
/// `port`'s limit has passed, and that `port` is ended.
#[tokio::test]
async fn a_stop_while_port_waits_is_reported_at_once() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({
        "port": "hang",
        "container": {
            "mode": "never",
            "stdout": ["app line 1"],
            "exit_after_ms": 500,
            "code": 2,
        },
    }));
    let limits = ContainerLimits {
        port: Duration::from_secs(10),
        ..ContainerLimits::default()
    };
    let settings = timing_out_in(&fixture, Duration::from_secs(60));
    let backend = fixture.backend(settings).with_limits(limits);
    let log = StatusLog::new();

    let began = Instant::now();
    let result = fixture.start(&backend, &log).await;
    let took = began.elapsed();

    assert_eq!(result, Err(StartError::Reported));
    assert!(took < Duration::from_secs(5), "{took:?}");
    let id = ported_id(&fixture.engine);
    let want = stopped_before_ready(2, &id, &its_last_lines(&["app line 1"]));
    ends_with_error(&statuses(&log).await, &want);
    let port = client_pid(&fixture.engine, |args| args == ["port", &id, "3838/tcp"]).await;
    assert!(ends(port).await, "port {port} still runs");
}

/// A `wait` that starts after `--rm` has removed the container is answered
/// not-found by Docker, which reads as a stop with no code, and with the kept
/// code by Podman; either answer alone decides, with no `inspect`.
#[tokio::test]
async fn a_removed_containers_wait_reads_as_gone() {
    let _serial = ONE_AT_A_TIME.lock().await;
    for (engine, code) in [("docker", None), ("podman", Some(5))] {
        let fixture = with_current_image(json!({
            "machine_socket": "",
            "port": engine,
            "wait_delay_ms": 1500,
            "container": {"mode": "never", "exit_after_ms": 500, "code": 5},
        }));
        let settings = ContainerSettings {
            engine: Some(engine.to_owned()),
            ..timing_out_in(&fixture, Duration::from_secs(60))
        };
        let backend = fixture.backend(settings);
        let log = StatusLog::new();

        let began = Instant::now();
        let result = fixture.start(&backend, &log).await;
        let took = began.elapsed();

        assert_eq!(result, Err(StartError::Reported), "{engine}");
        assert!(took < Duration::from_secs(5), "{engine}: {took:?}");
        let id = ported_id(&fixture.engine);
        let want = match code {
            Some(code) => stopped_before_ready(code, &id, PRINTED_NOTHING),
            None => gone_before_ready(&id, PRINTED_NOTHING),
        };
        ends_with_error(&statuses(&log).await, &want);
        let inspects = fixture.engine.calls_of("inspect");
        assert_eq!(inspects, Vec::<Vec<String>>::new(), "{engine}");
    }
}

/// The timeout reads the engine's own log of a container that
/// still runs, `logs --tail 5000`, before what was followed.
#[tokio::test]
async fn a_timeout_reads_the_containers_log_first() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"container": {
        "mode": "never",
        "stdout": ["still here"],
    }}));
    let backend = fixture.backend(timing_out_in(&fixture, Duration::from_secs(1)));
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert_eq!(result, Err(StartError::Reported));
    let id = ported_id(&fixture.engine);
    let statuses = statuses(&log).await;
    let message = statuses.last().and_then(|s| s.message.as_deref());
    assert!(
        message.is_some_and(|m| m.starts_with(TIMED_OUT_IN_1_S)),
        "{statuses:#?}"
    );
    assert_eq!(last_stderr(&statuses), "still here\n");
    assert_eq!(
        tails_read(&fixture.engine),
        [strings(&["logs", "--tail", "5000", &id])]
    );
}

// --- The container backend: the stop, its deadline and the panic hook ---

/// `cleanup`'s message.
const REMOVING: &str = "Removing container...";

/// `app_exit`'s message once `rm -f` has removed the container.
const REMOVED: &str = "Container removed. Shutting down...";

/// `app_exit`'s message when a command would not start or `rm -f` failed.
const SHUTDOWN_COMPLETE: &str = "Shutdown complete";

/// `app_exit`'s message after a stop that took no container.
const SHUTTING_DOWN: &str = "Shutting down...";

/// The three statuses for a stop that removes the container `id`, the
/// last one `app_exit` with `exit`.
fn removing(id: &str, exit: &str) -> Vec<Status> {
    vec![
        Status::new(Phase::StoppingServer, format!("Stopping container {id}...")),
        Status::new(Phase::Cleanup, REMOVING),
        Status::new(Phase::AppExit, exit),
    ]
}

/// The one status of a stop that took no container.
fn shutting_down() -> Vec<Status> {
    vec![Status::new(Phase::AppExit, SHUTTING_DOWN)]
}

/// [`Fixture::settings`] with `shutdown_timeout`, from which the stop's
/// deadline comes.
fn stopping_in(fixture: &Fixture, shutdown_timeout: Duration) -> ContainerSettings {
    ContainerSettings {
        shutdown_timeout,
        ..fixture.settings()
    }
}

/// Stops `backend` and gives the statuses pushed while it stopped.
async fn stop_statuses(backend: &Container, log: &Arc<StatusLog>) -> Vec<Status> {
    let mark = last_seq(log).await;
    backend.stop(log).await;
    statuses_after(log, mark).await
}

/// How many calls there have been with exactly `args`.
fn count_of(engine: &FakeEngine, args: &[&str]) -> usize {
    let want = strings(args);
    calls_as_strings(engine)
        .iter()
        .filter(|call| **call == want)
        .count()
}

/// Whether the call is a `run`.
fn is_run(args: &[String]) -> bool {
    args.first().is_some_and(|first| first == "run")
}

/// Waits up to 3 s for the daemon to hold no container.
async fn no_containers(engine: &FakeEngine) -> bool {
    wait_until(|| engine.containers().is_empty(), Duration::from_secs(3)).await
}

/// The statuses from the last `finding_runtime` on: the latest start's.
fn latest_start(statuses: &[Status]) -> &[Status] {
    let at = statuses
        .iter()
        .rposition(|s| s.phase == Phase::FindingRuntime)
        .unwrap_or_else(|| panic!("no finding_runtime in {statuses:#?}"));
    &statuses[at..]
}

/// A stop while the server is not ready yet supersedes the start, pushes the
/// three statuses and removes the container once.
#[tokio::test]
async fn a_stop_during_readiness_gives_three_statuses_and_one_removal() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"container": {"ready_after_ms": 60000}}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let start = async {
        let result = fixture.start(&backend, &log).await;
        (result, Instant::now())
    };
    let stop = async {
        // `Starting container...` comes before `run`, when the slot has no
        // ID yet.
        let registered = wait_until(|| backend.container_id().is_some(), LIMIT).await;
        assert!(registered, "{:#?}", statuses(&log).await);
        let id = backend.container_id().expect("the container's ID");
        let began = Instant::now();
        let after = stop_statuses(&backend, &log).await;
        (id, began, after)
    };
    let ((result, settled), (id, began, after)) = tokio::join!(start, stop);

    assert_eq!(result, Err(StartError::Superseded));
    let took = settled.saturating_duration_since(began);
    assert!(
        took < Duration::from_secs(4),
        "the start settled after {took:?}"
    );
    assert_eq!(after, removing(&id, REMOVED));
    assert_eq!(count_of(&fixture.engine, &["stop", "-t", "3", &id]), 1);
    assert_eq!(count_of(&fixture.engine, &["rm", "-f", &id]), 1);
    assert_eq!(fixture.engine.containers(), Vec::<Value>::new());
    assert!(!backend.is_running());
    assert_eq!(recorded(), None);
}

/// A stop after ready gives the same three statuses and removes the
/// container.
#[tokio::test]
async fn a_stop_after_ready() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let id = ready(&fixture, &backend, &log).await;

    let after = stop_statuses(&backend, &log).await;

    assert_eq!(after, removing(&id, REMOVED));
    assert_eq!(fixture.engine.containers(), Vec::<Value>::new());
    assert!(!backend.is_running());
    assert_eq!(recorded(), None);
}

/// The rows of Resource Usage for one reading of `server`.
fn usage_rows(server: ServerReading) -> Vec<Row> {
    Sampler::default().view(1.0, None, server).rows
}

/// A row of Resource Usage.
fn usage_row(key: &str, label: &str, cpu: &str, memory: &str) -> Row {
    Row {
        key: key.to_owned(),
        label: label.to_owned(),
        cpu: cpu.to_owned(),
        memory: memory.to_owned(),
    }
}

/// From ready on, the Container row is one `stats` call of the
/// start's engine, with the environment of its `run`.
#[tokio::test]
async fn the_container_row_reads_the_fake_engines_stats() {
    let _serial = ONE_AT_A_TIME.lock().await;
    debug::set_quiet_stderr(true);
    for (engine, cpu) in [("docker", "{{.CPUPerc}}"), ("podman", "{{.CPUNano}}")] {
        let fixture = with_current_image(json!({}));
        let backend = Backend::Container(fixture.backend(ContainerSettings {
            engine: Some(engine.to_owned()),
            ..fixture.settings()
        }));
        let Backend::Container(container) = &backend else {
            unreachable!("a container backend");
        };
        let log = StatusLog::new();
        assert_eq!(
            backend.usage_target(),
            UsageTarget::NotServing("Container"),
            "{engine}"
        );
        let id = ready(&fixture, container, &log).await;

        let rows = usage_rows(read_serving(|| backend.usage_target()).await);

        assert_eq!(
            rows[1..],
            [
                usage_row("server", "Container", "0.5 %", "10 MB"),
                usage_row("total", "Total", "...", "")
            ],
            "{engine}"
        );
        let template = format!("{cpu};{{{{.MemUsage}}}}");
        let stats = ["stats", "--no-stream", "--format", &template, &id];
        assert_eq!(fixture.engine.calls_of("stats"), [strings(&stats)]);
        let calls = fixture.engine.calls();
        let env_of = |verb: &str| {
            let call = calls.iter().find(|call| args(call)[0] == verb);
            &call.unwrap_or_else(|| panic!("no {verb} in {calls:#?}"))["env"]
        };
        assert_eq!(env_of("stats"), env_of("run"), "{engine}");
        backend.stop(&log).await;
    }
}

/// A container that the engine no longer knows
/// and one that the wrapper has stopped read `not running`, with no Total;
/// an engine that does not answer reads `unavailable`, with its error.
#[tokio::test]
async fn a_stopped_container_reads_not_running() {
    let _serial = ONE_AT_A_TIME.lock().await;
    debug::set_quiet_stderr(true);
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let id = ready(&fixture, &backend, &log).await;
    let serving = backend.usage_target();

    fixture.engine.set(json!({"daemon_down": true}));
    let down = read_server(serving.clone()).await;
    fixture.engine.set(json!({"daemon_down": false}));
    let ServerReading::Unavailable { label, reason } = &down else {
        panic!("{down:?}");
    };
    assert_eq!(*label, "Container");
    assert!(reason.contains("Cannot connect"), "{reason:?}");
    assert!(!reason.contains('\n'), "{reason:?}");
    let unavailable = usage_row("server", "Container", "unavailable", "");
    assert_eq!(usage_rows(down)[1..], [unavailable]);

    let not_running = || usage_row("server", "Container", "not running", "");
    let removed = fixture.engine.cli(Docker, &["rm", "-f", &id]);
    assert!(removed.status.success(), "{removed:?}");
    let rows = usage_rows(read_server(serving).await);
    assert_eq!(rows[1..], [not_running()]);

    backend.stop(&log).await;
    assert_eq!(backend.usage_target(), UsageTarget::NotServing("Container"));
    let rows = usage_rows(read_serving(|| backend.usage_target()).await);
    assert_eq!(rows[1..], [not_running()]);
}

/// A stop before `run` keeps the start from making a
/// container, and pushes only `app_exit` `Shutting down...`.
#[tokio::test]
async fn a_stop_before_run_creates_no_container() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"build": "hang", "build_line_count": 1}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let stop = async {
        // Once the build's last line shows, the build hangs with nothing
        // more to show.
        let hangs = wait_for_status(&log, LIMIT, |status| says(status, ONE_STEP)).await;
        assert!(hangs, "{:#?}", statuses(&log).await);
        stop_statuses(&backend, &log).await
    };
    let (result, after) = tokio::join!(fixture.start(&backend, &log), stop);
    tokio::time::sleep(Duration::from_millis(700)).await;

    assert_eq!(result, Err(StartError::Superseded));
    assert_eq!(fixture.engine.calls_of("run"), Vec::<Vec<String>>::new());
    assert_eq!(after, shutting_down());
}

/// A stop while `run` is in flight waits for `run` to return, and the start
/// removes the container `run` made, with no stop statuses but `app_exit`
/// `Shutting down...`.
#[tokio::test]
async fn a_stop_during_run_removes_the_container_once_run_returns() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"run_ms": 1500}));
    let backend = fixture.backend(stopping_in(&fixture, Duration::from_secs(10)));
    let log = StatusLog::new();

    let stop = async {
        let run = client_pid(&fixture.engine, is_run).await;
        let began = Instant::now();
        let after = stop_statuses(&backend, &log).await;
        (run, began.elapsed(), pid_alive(run), after)
    };
    let (result, (run, took, run_alive, after)) = tokio::join!(fixture.start(&backend, &log), stop);

    assert_eq!(result, Err(StartError::Superseded));
    assert!(
        !run_alive,
        "the run client {run} still ran when the stop returned"
    );
    assert!(took < Duration::from_secs(5), "the stop took {took:?}");
    assert_eq!(after, shutting_down());
    let stops = fixture.engine.calls_of("stop");
    assert_eq!(stops.len(), 1, "{stops:#?}");
    let id = stops[0][3].clone();
    assert_eq!(stops[0], strings(&["stop", "-t", "3", &id]));
    assert_eq!(id.len(), 12, "{id:?}");
    assert!(called(&fixture.engine, &["rm", "-f", &id]).await);
    assert_eq!(count_of(&fixture.engine, &["rm", "-f", &id]), 1);
    assert_eq!(fixture.engine.calls_of("port"), Vec::<Vec<String>>::new());
    assert!(no_containers(&fixture.engine).await);
    assert_eq!(recorded(), None);
    assert!(!backend.is_running());
}

/// When the deadline passes while `run` hangs, the
/// stop starts `rm -f <name>` and returns with no `app_exit`.
#[tokio::test]
async fn a_stop_while_run_hangs_removes_by_name() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"run": "hang_created"}));
    let limits = ContainerLimits {
        run: Duration::from_secs(3),
        ..ContainerLimits::default()
    };
    let settings = stopping_in(&fixture, Duration::from_secs(2));
    let backend = fixture.backend(settings).with_limits(limits);
    let log = StatusLog::new();

    let stop = async {
        client_pid(&fixture.engine, is_run).await;
        let began = Instant::now();
        backend.stop(&log).await;
        let took = began.elapsed();
        // Before `run` reaches its 3 s limit, so the stop started it.
        let name = name_in(&the_run(&fixture.engine));
        let removed = wait_until(
            || count_of(&fixture.engine, &["rm", "-f", &name]) > 0,
            Duration::from_secs(1),
        )
        .await;
        (took, removed)
    };
    let (result, (took, removed)) = tokio::join!(fixture.start(&backend, &log), stop);

    assert_eq!(result, Err(StartError::Superseded));
    assert!(took < Duration::from_secs(2), "the stop took {took:?}");
    assert!(removed, "{:#?}", calls_as_strings(&fixture.engine));
    assert!(no_containers(&fixture.engine).await);
    assert_eq!(with_phase(&log, Phase::AppExit).await, Vec::<Status>::new());
}

/// A failed `rm -f` ends the stop with `Shutdown complete`.
#[tokio::test]
async fn a_failed_rm_reads_shutdown_complete() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"rm": "fail"}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let id = ready(&fixture, &backend, &log).await;

    let after = stop_statuses(&backend, &log).await;

    assert_eq!(after, removing(&id, SHUTDOWN_COMPLETE));
}

/// An `rm -f` that finds the container gone, as
/// Podman before 5 answers once `--rm` has removed it, or as Docker's
/// daemon answers while that removal runs, ends the stop with `Container
/// removed. Shutting down...` and no WARN about the container.
#[tokio::test]
async fn a_stop_whose_rm_finds_nothing_says_removed() {
    let _serial = ONE_AT_A_TIME.lock().await;
    for mode in ["not-found", "in-progress"] {
        let fixture = with_current_image(json!({}));
        let backend = fixture.backend(fixture.settings());
        let log = StatusLog::new();
        let id = ready(&fixture, &backend, &log).await;
        fixture.engine.set(json!({"rm": mode}));
        let watch = watch_log();

        let after = stop_statuses(&backend, &log).await;

        assert_eq!(after, removing(&id, REMOVED), "{mode}");
        assert_eq!(count_of(&fixture.engine, &["rm", "-f", &id]), 1, "{mode}");
        let lines = watch.lines();
        assert!(
            !lines
                .iter()
                .any(|line| line.starts_with("WARN ") && line.contains(&id)),
            "{mode}: {lines:#?}"
        );
        assert_eq!(fixture.engine.containers(), Vec::<Value>::new(), "{mode}");
    }
}

/// A `stop -t 3` that fails still leads to `cleanup` and `rm -f`.
#[tokio::test]
async fn a_failed_stop_still_removes() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let id = ready(&fixture, &backend, &log).await;
    fixture.engine.set(json!({"stop": "fail"}));

    let after = stop_statuses(&backend, &log).await;

    assert_eq!(after, removing(&id, REMOVED));
    assert_eq!(count_of(&fixture.engine, &["rm", "-f", &id]), 1);
    assert_eq!(fixture.engine.containers(), Vec::<Value>::new());
}

/// A stop that finds the slot taken by a crash
/// report waits for that removal to reach its `rm -f`, runs none of its
/// own, and pushes only `app_exit` `Shutting down...`.
#[tokio::test]
async fn a_stop_waits_for_a_removal_in_progress() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let id = ready(&fixture, &backend, &log).await;
    fixture.engine.set(json!({"stop_ms": 1000}));

    let out = fixture.engine.cli(Docker, &["kill", &id]);
    assert!(out.status.success(), "{out:?}");
    the_crash(&log).await;
    let after = stop_statuses(&backend, &log).await;

    let want = strings(&["stop", "-t", "3", &id]);
    let stop = client_pid(&fixture.engine, |args| args == want.as_slice()).await;
    assert!(
        !pid_alive(stop),
        "the stop returned while `stop -t 3` ({stop}) still ran"
    );
    assert!(called(&fixture.engine, &["rm", "-f", &id]).await);
    assert_eq!(fixture.engine.calls_of("stop"), [want]);
    assert_eq!(fixture.engine.calls_of("rm"), [strings(&["rm", "-f", &id])]);
    assert_eq!(after, shutting_down());
}

/// Once the deadline passes, the stop starts a last
/// `rm -f`, does not wait for it, and returns with no further status.
#[tokio::test]
async fn the_deadline_starts_a_last_rm_and_returns() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(stopping_in(&fixture, Duration::from_secs(2)));
    let log = StatusLog::new();
    let id = ready(&fixture, &backend, &log).await;
    fixture.engine.set(json!({"stop_ms": 5000}));

    let began = Instant::now();
    let after = stop_statuses(&backend, &log).await;
    let took = began.elapsed();

    assert!(took < Duration::from_secs(2), "the stop took {took:?}");
    let removed = wait_until(
        || count_of(&fixture.engine, &["rm", "-f", &id]) > 0,
        Duration::from_secs(1),
    )
    .await;
    assert!(removed, "{:#?}", calls_as_strings(&fixture.engine));
    assert!(no_containers(&fixture.engine).await);
    let stopping = Status::new(Phase::StoppingServer, format!("Stopping container {id}..."));
    assert_eq!(after, [stopping]);
}

/// Once the deadline passes, the last `rm -f` also goes to each
/// removal still in progress, here a crash report's, whose `stop -t 3`
/// would hold its own `rm -f` back for 5 s.
#[tokio::test]
async fn the_deadline_also_removes_what_is_still_being_removed() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(stopping_in(&fixture, Duration::from_secs(2)));
    let log = StatusLog::new();
    let id = ready(&fixture, &backend, &log).await;
    fixture.engine.set(json!({"stop_ms": 5000}));
    let out = fixture.engine.cli(Docker, &["kill", &id]);
    assert!(out.status.success(), "{out:?}");
    the_crash(&log).await;

    let began = Instant::now();
    let after = stop_statuses(&backend, &log).await;
    let took = began.elapsed();

    assert!(took < Duration::from_secs(2), "the stop took {took:?}");
    let removed = wait_until(
        || count_of(&fixture.engine, &["rm", "-f", &id]) > 0,
        Duration::from_secs(1),
    )
    .await;
    assert!(removed, "{:#?}", calls_as_strings(&fixture.engine));
    assert_eq!(after, Vec::<Status>::new());
}

/// A quit whose container stop passes its deadline, with the
/// same `shutdown_timeout` as the app gives both, exits within it and the
/// stop's last `rm -f` removes the container.
#[tokio::test(flavor = "multi_thread")]
async fn a_quit_past_the_deadline_removes_the_container() {
    let _serial = ONE_AT_A_TIME.lock().await;
    debug::set_quiet_stderr(true);
    let fixture = with_current_image(json!({}));
    let limit = Duration::from_millis(300);
    let backend = Arc::new(Backend::Container(
        fixture.backend(stopping_in(&fixture, limit)),
    ));
    let log = StatusLog::new();
    let window = TestWindow::single(&log);
    let started = settled(&log, backend.start(Arc::clone(&log))).await;
    assert!(started.is_ok(), "{:#?}", statuses(&log).await);
    let Backend::Container(container) = &*backend else {
        unreachable!("a container backend");
    };
    let id = container.container_id().expect("the container's ID");
    assert!(window.session.server_running());
    fixture.engine.set(json!({"stop_ms": 5000}));
    let shown = Arc::new(Notify::new());
    shown.notify_one();
    let parts = QuitParts {
        session: Arc::clone(&window.session),
        backend: Some(Arc::clone(&backend)),
        suite: None,
        log: Arc::clone(&log),
        shutdown_timeout: limit,
        installing: false,
        rt: Handle::current(),
    };
    let exits = Exits::default();
    let began = Instant::now();

    let run = run_quit(parts, shown, exits.exit());

    assert!(run.is_some());
    let exited = exits.first(LIMIT).await.expect("the exit");
    assert!(exited - began < Duration::from_millis(1300));
    let removed = wait_until(
        || count_of(&fixture.engine, &["rm", "-f", &id]) > 0,
        Duration::from_secs(1),
    )
    .await;
    assert!(removed, "{:#?}", calls_as_strings(&fixture.engine));
    assert!(no_containers(&fixture.engine).await);
}

/// `stop -t 3` runs outside the process-group registry, so killing
/// the registered groups leaves it to end by itself.
#[cfg(unix)]
#[tokio::test]
async fn removal_outlives_the_registry() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let id = ready(&fixture, &backend, &log).await;
    fixture.engine.set(json!({"stop_ms": 1500}));

    let began = Instant::now();
    let kill_the_registry = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        shinytauri_wrapper::process::kill_registered_groups();
        let want = strings(&["stop", "-t", "3", &id]);
        let stop = client_pid(&fixture.engine, |args| args == want.as_slice()).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        (stop, pid_alive(stop))
    };
    let (after, (stop, alive)) = tokio::join!(stop_statuses(&backend, &log), kill_the_registry);
    let took = began.elapsed();

    assert!(alive, "`stop -t 3` ({stop}) ended with the registry");
    assert!(
        took >= Duration::from_millis(1400),
        "the stop took {took:?}"
    );
    assert_eq!(after, removing(&id, REMOVED));
}

/// A start superseded while its `run` is in flight removes its own
/// container quietly, and the newer start's container stays.
#[tokio::test]
async fn a_superseded_start_leaves_the_next_container_alone() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"run_ms": 1500}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let newer = async {
        client_pid(&fixture.engine, is_run).await;
        fixture.start(&backend, &log).await
    };
    let (first, second) = tokio::join!(fixture.start(&backend, &log), newer);

    assert_eq!(first, Err(StartError::Superseded));
    assert!(second.is_ok(), "{:#?}", statuses(&log).await);
    let b = backend.container_id().expect("B's ID");
    let stopped = wait_until(
        || !fixture.engine.calls_of("stop").is_empty(),
        Duration::from_secs(5),
    )
    .await;
    assert!(stopped, "{:#?}", calls_as_strings(&fixture.engine));
    let stops = fixture.engine.calls_of("stop");
    assert_eq!(stops.len(), 1, "{stops:#?}");
    let a = stops[0][3].clone();
    assert_ne!(a, b);
    assert!(called(&fixture.engine, &["rm", "-f", &a]).await);
    let only_b = wait_until(
        || {
            let containers = fixture.engine.containers();
            containers.len() == 1
                && containers[0]["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with(&b))
        },
        Duration::from_secs(3),
    )
    .await;
    assert!(only_b, "{:#?}", fixture.engine.containers());
    let statuses = statuses(&log).await;
    assert_eq!(
        statuses.last(),
        Some(&Status::new(Phase::ServerReady, READY)),
        "{statuses:#?}"
    );
    let stops = [Phase::StoppingServer, Phase::Cleanup, Phase::AppExit];
    assert!(
        !statuses.iter().any(|s| stops.contains(&s.phase)),
        "{statuses:#?}"
    );
    assert!(backend.is_running());
}

/// A start that a stop superseded never touches the
/// container of the start after it, not even once its own start-up limit
/// has passed.
#[tokio::test]
async fn a_stopped_start_never_touches_the_next_container() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({"container": {"mode": "never"}}));
    let backend = fixture.backend(timing_out_in(&fixture, Duration::from_millis(1500)));
    let log = StatusLog::new();

    let began = Instant::now();
    let stop = async {
        let registered = wait_until(|| backend.container_id().is_some(), LIMIT).await;
        assert!(registered, "{:#?}", statuses(&log).await);
        backend.stop(&log).await;
    };
    let (first, ()) = tokio::join!(fixture.start(&backend, &log), stop);
    assert_eq!(first, Err(StartError::Superseded));
    fixture.engine.set(json!({"container": {"mode": "serve"}}));
    let second = fixture.start(&backend, &log).await;
    assert!(second.is_ok(), "{:#?}", statuses(&log).await);
    let b = backend.container_id().expect("B's ID");
    let mark = last_seq(&log).await;
    tokio::time::sleep(Duration::from_millis(3500).saturating_sub(began.elapsed())).await;

    assert_eq!(backend.container_id(), Some(b.clone()));
    assert_eq!(count_of(&fixture.engine, &["stop", "-t", "3", &b]), 0);
    assert_eq!(count_of(&fixture.engine, &["rm", "-f", &b]), 0);
    assert_eq!(statuses_after(&log, mark).await, Vec::<Status>::new());
}

/// The statuses of an old app's teardown never follow the
/// next start's first status: neither a stop that removes a container nor
/// one that took a slot with no ID.
#[tokio::test]
async fn the_old_apps_teardown_statuses_do_not_reach_the_next() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let a = ready(&fixture, &backend, &log).await;
    fixture.engine.set(json!({"stop_ms": 500}));

    let newer = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        fixture.start(&backend, &log).await
    };
    let ((), second) = tokio::join!(backend.stop(&log), newer);

    assert!(second.is_ok(), "{:#?}", statuses(&log).await);
    let b = backend.container_id().expect("B's ID");
    assert!(called(&fixture.engine, &["rm", "-f", &a]).await);
    let all = statuses(&log).await;
    let latest = latest_start(&all);
    assert!(
        !latest
            .iter()
            .any(|s| matches!(s.phase, Phase::Cleanup | Phase::AppExit)),
        "{all:#?}"
    );
    assert_eq!(
        latest.last(),
        Some(&Status::new(Phase::ServerReady, READY)),
        "{all:#?}"
    );
    let b_runs = fixture
        .engine
        .containers()
        .iter()
        .any(|c| c["id"].as_str().is_some_and(|id| id.starts_with(&b)));
    assert!(b_runs, "{:#?}", fixture.engine.containers());
    assert!(backend.is_running());

    // A stop that took a slot with no ID pushes under its own generation
    // too.
    let fixture = with_current_image(json!({"run_ms": 1500}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let stop = async {
        client_pid(&fixture.engine, is_run).await;
        backend.stop(&log).await;
    };
    let newer = async {
        client_pid(&fixture.engine, is_run).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        fixture.start(&backend, &log).await
    };
    let (first, (), second) = tokio::join!(fixture.start(&backend, &log), stop, newer);

    assert_eq!(first, Err(StartError::Superseded));
    assert!(second.is_ok(), "{:#?}", statuses(&log).await);
    let all = statuses(&log).await;
    let latest = latest_start(&all);
    assert!(
        !latest.iter().any(|s| s.phase == Phase::AppExit),
        "{all:#?}"
    );
    assert_eq!(
        latest.last(),
        Some(&Status::new(Phase::ServerReady, READY)),
        "{all:#?}"
    );
}

/// The panic hook starts `rm -f` of the recorded
/// container.
#[tokio::test]
async fn the_panic_hook_removes_the_recorded_container() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let id = ready(&fixture, &backend, &log).await;

    remove_recorded_container();

    let removed = wait_until(
        || count_of(&fixture.engine, &["rm", "-f", &id]) > 0,
        Duration::from_secs(2),
    )
    .await;
    assert!(removed, "{:#?}", calls_as_strings(&fixture.engine));
    assert!(no_containers(&fixture.engine).await);
}

// --- The container backend: an app per start ---

/// The mtime of each suite app's file: 1,700,000,000 s after 1970.
const SUITE_MTIME: Duration = Duration::from_secs(1_700_000_000);

/// `<resources>/apps/<id>`, a suite's container app, holding only
/// `file` with `text`, whose mtime is [`SUITE_MTIME`]; gives the folder.
fn suite_app(fixture: &Fixture, id: &str, file: &str, text: &str) -> PathBuf {
    let folder = fixture.resources().join("apps").join(id);
    fs::create_dir_all(&folder).expect("the app's folder");
    let path = folder.join(file);
    fs::write(&path, text).expect("write the app's file");
    OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|opened| opened.set_modified(UNIX_EPOCH + SUITE_MTIME))
        .expect("set the file's mtime");
    folder
}

/// The suite app `id` in `folder`, of type `app_type`.
fn source(folder: &Path, app_type: &str, id: &str) -> AppSource {
    AppSource {
        folder: folder.to_path_buf(),
        app_type: app_type.to_owned(),
        app_id: Some(id.to_owned()),
    }
}

/// `app-<the fingerprint of the suite app id in folder>`, the name of its
/// copy.
fn suite_copy_name(folder: &Path, id: &str) -> String {
    let fingerprint = app_fingerprint(folder, Some(id)).expect("the app's fingerprint");
    format!("app-{fingerprint}")
}

/// Whether `name` is `app-` and 16 lowercase hex characters.
fn is_copy_name(name: &str) -> bool {
    name.strip_prefix("app-").is_some_and(|hex| {
        hex.len() == 16
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// The fake's `images` with each of `images` current for the fixture's
/// Dockerfile.
fn current_images(fixture: &Fixture, images: &[&str]) -> Value {
    let label = json!({"io.shinytauri.dockerfile": fixture.label()});
    let images: Map<String, Value> = images
        .iter()
        .map(|image| ((*image).to_owned(), label.clone()))
        .collect();
    Value::Object(images)
}

/// On one backend with `settings`, starts and stops an `r-shiny` app, then
/// a `py-shiny` app; gives the image each `run` named, in order.
async fn images_run_for_r_then_python(
    fixture: &Fixture,
    settings: ContainerSettings,
) -> Vec<String> {
    let backend = fixture.backend(settings);
    for (id, app_type, file) in [
        ("dash", "r-shiny", "app.R"),
        ("plots", "py-shiny", "app.py"),
    ] {
        let folder = suite_app(fixture, id, file, "app\n");
        let log = StatusLog::new();
        let result = fixture
            .start_app(&backend, &log, source(&folder, app_type, id))
            .await;
        let statuses = statuses(&log).await;
        assert!(result.is_ok(), "{app_type}: {statuses:#?}");
        backend.stop(&log).await;
    }
    fixture
        .engine
        .calls_of("run")
        .into_iter()
        .map(|run| run.last().expect("the run's image").clone())
        .collect()
}

/// Two suite apps whose files have the same names, sizes and
/// mtimes, started in turn on the one backend, each mount a copy of their
/// own folder.
#[tokio::test]
async fn two_apps_with_equal_listings_mount_their_own_copies() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({}));
    let one = suite_app(&fixture, "one", "app.R", "ui <- 'one'\n");
    let two = suite_app(&fixture, "two", "app.R", "ui <- 'two'\n");
    assert_eq!(
        app_fingerprint(&one, None).expect("one's fingerprint"),
        app_fingerprint(&two, None).expect("two's fingerprint"),
        "the two apps' listings differ"
    );
    let backend = fixture.backend(fixture.settings());
    let copies = copies_in(&fixture.home());
    let (one_name, two_name) = (suite_copy_name(&one, "one"), suite_copy_name(&two, "two"));
    let (one_copy, two_copy) = (copies.join(&one_name), copies.join(&two_name));

    let one_log = StatusLog::new();
    let one_result = fixture
        .start_app(&backend, &one_log, source(&one, "r-shiny", "one"))
        .await;
    // The next start deletes this copy once no container runs.
    let one_text = fs::read_to_string(one_copy.join("app.R")).ok();
    backend.stop(&one_log).await;
    let two_log = StatusLog::new();
    let two_result = fixture
        .start_app(&backend, &two_log, source(&two, "r-shiny", "two"))
        .await;
    let two_text = fs::read_to_string(two_copy.join("app.R")).ok();
    backend.stop(&two_log).await;

    for (log, result) in [(&one_log, &one_result), (&two_log, &two_result)] {
        let statuses = statuses(log).await;
        assert!(result.is_ok(), "{statuses:#?}");
    }
    assert_ne!(one_name, two_name);
    assert!(is_copy_name(&one_name), "{one_name}");
    assert!(is_copy_name(&two_name), "{two_name}");
    let mounts: Vec<String> = fixture
        .engine
        .calls_of("run")
        .iter()
        .map(|run| mount_in(run))
        .collect();
    assert_eq!(mounts, [mount_of(&one_copy), mount_of(&two_copy)]);
    assert_eq!(one_text.as_deref(), Some("ui <- 'one'\n"));
    assert_eq!(two_text.as_deref(), Some("ui <- 'two'\n"));
}

/// With no image and no slug, each start names the app's own
/// image by the type of the app it starts, not the type in its settings.
#[tokio::test]
async fn each_start_names_the_image_by_its_own_type() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({}));
    let images = ["shinytauri/r-shiny:4.6.2", "shinytauri/py-shiny:4.6.2"];
    let current = current_images(&fixture, &images);
    fixture.engine.set(json!({"images": current}));
    let settings = ContainerSettings {
        slug: None,
        ..fixture.settings()
    };
    assert_eq!(settings.image, None);

    let ran = images_run_for_r_then_python(&fixture, settings).await;

    assert_eq!(ran, images);
}

/// Every app of a suite runs the suite's own image,
/// `shinytauri/<suite slug>:<tag>`, whatever its type.
#[tokio::test]
async fn a_suite_image_is_named_after_the_suite() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({}));
    let image = "shinytauri/my-suite:4.6.2";
    let current = current_images(&fixture, &[image]);
    fixture.engine.set(json!({"images": current}));
    let settings = ContainerSettings {
        slug: Some("my-suite".to_owned()),
        ..fixture.settings()
    };
    assert_eq!(settings.image, None);

    let ran = images_run_for_r_then_python(&fixture, settings).await;

    assert_eq!(ran, [image, image]);
}

// --- The container backend: the image built before ---

/// The opening status of a build of an image whose label names other
/// files.
const REBUILDING: &str = "Rebuilding container image for this version of the app...";

/// The reason when the rebuild failed and the image built before was
/// used.
const BUILD_FAILED: &str = "This version of the app could not build its container image, so \
     the image built before was used. It may lack packages this version needs. The build failed \
     with:";

/// The reason when the engine could not read the image's label.
const LABEL_UNREADABLE: &str = "The container engine could not say which files the container \
     image was built from, so the image was used as it is. It may be out of date. The engine \
     said:";

/// What the fake's label inspect prints when it fails.
const CANNOT_CONNECT: &str = "Cannot connect to the Docker daemon at \
     unix:///var/run/docker.sock. Is the docker daemon running?";

/// The last line of the build error on Docker.
const ENSURE_DOCKER: &str =
    "Ensure Docker is running and has internet access for pulling base images.";

/// The fake's `images` with [`OWN_IMAGE`] built from other files.
fn old_image() -> Value {
    json!({OWN_IMAGE: {"io.shinytauri.dockerfile": "000000000000"}})
}

/// A fixture whose own image was built from other files and whose rebuild
/// fails, with the fake's other settings `cfg`.
fn failing_rebuild(cfg: Value) -> Fixture {
    let fixture = Fixture::new(json!({"build": "fail", "images": old_image()}));
    fixture.engine.set(cfg);
    fixture
}

/// The build error for the fake's own build lines.
fn the_build_error() -> String {
    let lines = ["#1 [internal] load build definition", "#2 DONE 0.1s"];
    build_error("Docker", &lines.map(str::to_owned))
}

/// What the note adds to a message: `\n\n<reason>\n` and the last 15
/// lines of `error` that are not blank.
fn screen_note(reason: &str, error: &str) -> String {
    format!("\n\n{reason}\n{}", last_lines(error, 15))
}

/// What the note adds to `detail.stderr`: `\n\n<reason>\n<error>`.
fn detail_note(reason: &str, error: &str) -> String {
    format!("\n\n{reason}\n{error}")
}

/// The WARN lines a log watch saw that name [`OWN_IMAGE`].
fn warns_on_the_image(watch: &debug::LogWatch) -> Vec<String> {
    watch
        .lines()
        .into_iter()
        .filter(|line| line.starts_with("WARN ") && line.contains(OWN_IMAGE))
        .collect()
}

/// `text`, which holds no control character but line feeds, with each of
/// its lines indented two spaces, as the log writes an engine's or a
/// build's text after a line of its own.
fn indented(text: &str) -> String {
    text.split('\n')
        .map(|line| format!("  {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The WARN when the rebuild failed with `error`.
fn build_failed_warn(error: &str) -> String {
    format!(
        "WARN Could not build container image {OWN_IMAGE} again, so using the image built \
         before.\n{}",
        indented(error)
    )
}

/// The WARN when the label could not be read, the image being used (`using it
/// as it is`) or built (`building it`).
fn label_unreadable_warn(then: &str) -> String {
    format!(
        "WARN Could not read which files container image {OWN_IMAGE} was built from, so \
         {then}.\n{}",
        indented(CANNOT_CONNECT)
    )
}

/// The last status, which must be `error`.
fn last_error(statuses: &[Status]) -> &Status {
    let last = statuses.last().expect("a status");
    assert_eq!(last.phase, Phase::Error, "{statuses:#?}");
    last
}

/// A status's message and `detail.stderr`, which it must have.
fn message_and_stderr(status: &Status) -> (&str, &str) {
    let message = status.message.as_deref().expect("a message");
    let stderr = detail(status)["stderr"]
        .as_str()
        .unwrap_or_else(|| panic!("no detail.stderr in {status:#?}"));
    (message, stderr)
}

/// When the rebuild of an image built from other files
/// fails, the app starts from the image built before, and a WARN names the
/// image and the whole build error.
#[tokio::test]
async fn a_failed_rebuild_uses_the_image_built_before() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = failing_rebuild(json!({}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let watch = watch_log();

    let result = fixture.start(&backend, &log).await;

    let statuses = statuses(&log).await;
    assert!(result.is_ok(), "{statuses:#?}");
    assert_eq!(with_phase(&log, Phase::Error).await, Vec::<Status>::new());
    assert_eq!(builds(&fixture.engine).len(), 1);
    assert_eq!(
        the_run(&fixture.engine).last().map(String::as_str),
        Some(OWN_IMAGE)
    );
    assert_eq!(
        warns_on_the_image(&watch),
        [build_failed_warn(&the_build_error())]
    );
    backend.stop(&log).await;
}

/// The WARN of a start that runs on the image
/// built before reaches the log file, as
/// `vignettes/container-strategy.qmd:95` says. The build's text after the
/// WARN's first line is indented, its colour codes escaped, so a build
/// line that reads as a log line stays inside the WARN.
#[tokio::test]
async fn the_image_fallback_warn_reaches_the_file() {
    let _serial = ONE_AT_A_TIME.lock().await;
    debug::set_quiet_stderr(true);
    let forged = "[2026-12-10T00:00:00.000Z] [ERROR] forged";
    let fixture = failing_rebuild(json!({
        "build_lines": ["\u{1b}[31mfallback build failed\u{1b}[0m", forged],
    }));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let folder = tempfile::tempdir().expect("a log folder");
    // The file takes only this test's lines: those held for it go.
    logfile::no_file();
    let path = logfile::open(folder.path(), SystemTime::now()).expect("the log file opens");

    let result = fixture.start(&backend, &log).await;
    backend.stop(&log).await;
    // Later tests' lines go nowhere, and the folder can go.
    logfile::no_file();

    assert!(result.is_ok(), "{:#?}", statuses(&log).await);
    let text = fs::read_to_string(&path).expect("read the log file");
    let warn = [
        format!(
            "[WARN] Could not build container image {OWN_IMAGE} again, so using the image \
             built before."
        ),
        "  The container image could not be built.".to_owned(),
        "  ".to_owned(),
        format!("  Image: {OWN_IMAGE}"),
        "  ".to_owned(),
        "  Last lines of the build's output:".to_owned(),
        "  \\u{1b}[31mfallback build failed\\u{1b}[0m".to_owned(),
        format!("  {forged}"),
        "  ".to_owned(),
        format!("  {ENSURE_DOCKER}"),
    ]
    .join("\n");
    assert!(text.contains(&format!("{warn}\n")), "{text}");
    assert!(!text.contains('\u{1b}'), "{text:?}");
    assert!(!text.lines().any(|line| line.starts_with(forged)), "{text}");
}

/// A start on the image built before that then fails,
/// at the startup timeout or by an exit before ready, ends its message
/// with the note and the last 15 lines of the build error, and its details
/// with the note and the whole build error.
#[tokio::test]
async fn a_start_on_the_image_built_before_names_the_build_error() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = failing_rebuild(json!({"container": {"mode": "never", "stdout": ["out1"]}}));
    let error = the_build_error();

    let timing_out = fixture.backend(timing_out_in(&fixture, Duration::from_secs(1)));
    let log = StatusLog::new();
    let timed_out = fixture.start(&timing_out, &log).await;
    let timeout = last_error(&statuses(&log).await).clone();
    fixture.engine.set(exiting_before_ready(1));
    let exiting = fixture.backend(timing_out_in(&fixture, Duration::from_secs(60)));
    let log = StatusLog::new();
    let exited = fixture.start(&exiting, &log).await;
    let exit = last_error(&statuses(&log).await).clone();

    assert_eq!(timed_out, Err(StartError::Reported));
    assert_eq!(exited, Err(StartError::Reported));
    let first_lines = [
        TIMED_OUT_IN_1_S,
        "The container stopped before the Shiny server was ready (exit code 1).",
    ];
    for (status, first) in [(&timeout, first_lines[0]), (&exit, first_lines[1])] {
        let (message, stderr) = message_and_stderr(status);
        assert!(message.starts_with(first), "{message}");
        assert!(
            message.ends_with(&screen_note(BUILD_FAILED, &error)),
            "{message}"
        );
        assert!(
            stderr.ends_with(&detail_note(BUILD_FAILED, &error)),
            "{stderr:?}"
        );
    }
    assert_eq!(builds(&fixture.engine).len(), 2);
}

/// A failed `run` on the image built before ends its message
/// with the note and its details with the note and the whole build error;
/// the host port failure gets no note.
#[tokio::test]
async fn a_failed_run_on_the_image_built_before_names_the_build_error() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = failing_rebuild(json!({
        "run": "fail",
        "run_raw": [{"pipe": "err", "text": "boom\n"}],
    }));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let error = the_build_error();

    let result = fixture.start(&backend, &log).await;

    assert_eq!(result, Err(StartError::Reported));
    let message = format!(
        "Failed to start container (exit code 125)\nEngine: docker\nImage: {OWN_IMAGE}\nError: \
         boom\nError: fake run failed{}",
        screen_note(BUILD_FAILED, &error)
    );
    let stderr = ends_with_error(&statuses(&log).await, &message);
    assert_eq!(
        stderr,
        format!(
            "boom\nError: fake run failed{}",
            detail_note(BUILD_FAILED, &error)
        )
    );

    let fixture = failing_rebuild(json!({"port": "hang"}));
    let limits = ContainerLimits {
        port: Duration::from_secs(1),
        ..ContainerLimits::default()
    };
    let backend = fixture.backend(fixture.settings()).with_limits(limits);
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert_eq!(result, Err(StartError::Reported));
    let statuses = statuses(&log).await;
    assert_eq!(
        statuses.last(),
        Some(&Status::new(Phase::Error, NO_HOST_PORT)),
        "{statuses:#?}"
    );
    assert!(
        !statuses.iter().any(|status| mentions(status, BUILD_FAILED)),
        "{statuses:#?}"
    );
}

/// The error screen shows the last 15 lines of the
/// container's log and of the build error, in under 50 lines, and Show
/// details all of both.
#[tokio::test]
async fn the_error_screen_holds_last_lines_and_details_all() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let build_lines: Vec<String> = (1..=60).map(|n| format!("build line {n}")).collect();
    let app_lines: Vec<String> = (1..=40).map(|n| format!("app line {n}")).collect();
    let fixture = failing_rebuild(json!({
        "build_lines": build_lines,
        "container": {"mode": "never", "exit_after_ms": 500, "code": 1, "stdout": app_lines},
    }));
    let backend = fixture.backend(timing_out_in(&fixture, Duration::from_secs(60)));
    let log = StatusLog::new();

    let result = fixture.start(&backend, &log).await;

    assert_eq!(result, Err(StartError::Reported));
    let statuses = statuses(&log).await;
    let (message, stderr) = message_and_stderr(last_error(&statuses));
    assert!(
        message.starts_with("The container stopped before the Shiny server was ready"),
        "{message}"
    );
    let lines: Vec<&str> = message.lines().collect();
    assert!(lines.len() < 50, "{} lines: {message}", lines.len());
    for n in 26..=40 {
        assert!(
            lines.contains(&format!("app line {n}").as_str()),
            "{message}"
        );
    }
    assert!(!lines.contains(&"app line 25"), "{message}");
    let reason = lines
        .iter()
        .position(|line| {
            line.starts_with(
                "This version of the app could not build its container image, so the image \
                 built before was used.",
            )
        })
        .unwrap_or_else(|| panic!("no reason in {message}"));
    let build_tail: Vec<String> = (47..=60)
        .map(|n| format!("build line {n}"))
        .chain([ENSURE_DOCKER.to_owned()])
        .collect();
    assert_eq!(lines[reason + 1..], build_tail, "{message}");
    assert!(!lines.contains(&"build line 46"), "{message}");
    assert!(
        stderr.lines().any(|line| line == "app line 1"),
        "{stderr:?}"
    );
    assert!(
        stderr.lines().any(|line| line == "build line 1"),
        "{stderr:?}"
    );
}

/// A first build that fails ends the start with its error
/// and no WARN about an image built before.
#[tokio::test]
async fn a_first_build_that_fails_gives_no_warn() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({"build": "fail"}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let watch = watch_log();

    let result = fixture.start(&backend, &log).await;

    assert_eq!(result, Err(StartError::Reported));
    assert_eq!(
        statuses(&log).await.last(),
        Some(&image_error(&the_build_error()))
    );
    let again = format!("Could not build container image {OWN_IMAGE}");
    let lines = watch.lines();
    assert!(
        !lines.iter().any(|line| line.contains(&again)),
        "{lines:#?}"
    );
}

/// An engine that cannot read the label of an image that
/// is there gets the image used as it is, with no build and a WARN naming
/// the engine's answer; a start that then stops before ready ends with the
/// note and that answer.
#[tokio::test]
async fn an_unreadable_label_uses_the_image_as_it_is() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = with_current_image(json!({
        "label_inspect": "fail",
        "label_inspect_error": CANNOT_CONNECT,
    }));
    let backend = fixture.backend(timing_out_in(&fixture, Duration::from_secs(60)));
    let first = StatusLog::new();
    let watch = watch_log();

    let started = fixture.start(&backend, &first).await;
    let warned = warns_on_the_image(&watch);
    backend.stop(&first).await;
    fixture.engine.set(exiting_before_ready(3));
    let log = StatusLog::new();
    let ended = fixture.start(&backend, &log).await;

    assert!(started.is_ok(), "{:#?}", statuses(&first).await);
    assert_eq!(warned, [label_unreadable_warn("using it as it is")]);
    assert_eq!(builds(&fixture.engine), Vec::<Vec<String>>::new());
    assert_eq!(ended, Err(StartError::Reported));
    let statuses = statuses(&log).await;
    let (message, stderr) = message_and_stderr(last_error(&statuses));
    let note = format!("\n\n{LABEL_UNREADABLE}\n{CANNOT_CONNECT}");
    assert!(
        message.starts_with("The container stopped before the Shiny server was ready"),
        "{message}"
    );
    assert!(message.ends_with(&note), "{message}");
    assert!(stderr.ends_with(&note), "{stderr:?}");
}

/// An engine that cannot read the label, with no image
/// there, gets a build and a WARN naming the engine's answer.
#[tokio::test]
async fn an_unreadable_label_without_an_image_builds() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = Fixture::new(json!({
        "label_inspect": "fail",
        "label_inspect_error": CANNOT_CONNECT,
    }));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();
    let watch = watch_log();

    let result = fixture.start(&backend, &log).await;

    assert!(result.is_ok(), "{:#?}", statuses(&log).await);
    assert_eq!(
        builds(&fixture.engine),
        [build_call(&fixture, true, &fixture.label())]
    );
    assert_eq!(
        warns_on_the_image(&watch),
        [label_unreadable_warn("building it")]
    );
    assert!(
        with_phase(&log, Phase::DownloadingRuntime)
            .await
            .contains(&opening(BUILDING))
    );
    backend.stop(&log).await;
}

/// A build opens with `Rebuilding container image for this version
/// of the app...` for an image built from other files, and with `Building
/// container image (first launch)...` when there is none.
#[tokio::test]
async fn the_build_status_says_rebuilding_for_an_old_label() {
    let _serial = ONE_AT_A_TIME.lock().await;
    for (images, opens, not) in [
        (old_image(), REBUILDING, BUILDING),
        (json!({}), BUILDING, REBUILDING),
    ] {
        let fixture = Fixture::new(json!({"images": images}));
        let backend = fixture.backend(fixture.settings());
        let log = StatusLog::new();

        let result = fixture.start(&backend, &log).await;

        let opened = with_phase(&log, Phase::DownloadingRuntime).await;
        assert!(result.is_ok(), "{images}: {:#?}", statuses(&log).await);
        assert!(opened.contains(&opening(opens)), "{images}: {opened:#?}");
        assert!(
            !opened.iter().any(|s| says(s, not)),
            "{images}: {opened:#?}"
        );
        backend.stop(&log).await;
    }
}

/// A crash after ready on the image built before reports the
/// crash with no note.
#[tokio::test]
async fn the_note_is_not_on_a_crash_after_ready() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fixture = failing_rebuild(json!({"container": {
        "stdout": ["crash line"],
        "exit_after_ms": 1500,
        "code": 2,
    }}));
    let backend = fixture.backend(fixture.settings());
    let log = StatusLog::new();

    let id = ready(&fixture, &backend, &log).await;
    let crash = the_crash(&log).await;

    let want = stopped_unexpectedly(2, &id, &its_last_lines(&["crash line"]));
    assert!(says(&crash, &want), "{crash:#?}");
    assert!(!mentions(&crash, BUILD_FAILED), "{crash:#?}");
    assert!(!mentions(&crash, "could not build"), "{crash:#?}");
}
