//! A fake `docker` and `podman` for the container tests.
//!
//! The tests put it in one folder as `docker` and `podman`, with its
//! settings in `fake-docker.json` beside it, and it answers as the engine
//! its file is named after. Each call appends one JSON line to
//! `fake-docker.log` there: the engine, the pid, the arguments and the
//! engine variables. A template after `--format` that holds a quote fails at
//! once, as a template quoted for a shell would. Each command reads
//! its arguments against the flags the wrapper uses, so a flag the fake does
//! not know fails as `unknown flag`, as on a real engine.
//!
//! The commands a client answers alone (`--version`, `context inspect`,
//! `machine inspect`, and `buildx version` as `docker`) are answered here.
//! Any other goes as one JSON line over TCP to the fake daemon, whose port
//! is in `fake-docker-daemon.port`, and the client prints the daemon's frames
//! as they come: `{"out": <line>}` on stdout, `{"err": <line>}` on stderr,
//! `{"raw": [<bytes>], "pipe": "out"|"err"}` written as the bytes are (at
//! most 64 KiB a frame, so a long write goes in several), and
//! `{"exit": <code>}` to end. With no daemon it prints the engine's
//! cannot-connect text and exits 1 (Docker) or 125 (Podman).
//!
//! With the first argument `--fake-daemon` it is that daemon, which the test
//! fixture starts and ends. Its containers are threads, each with a listener
//! on `127.0.0.1` for its host port, so a container outlives the client that
//! ran it, as a real one does. After each change the daemon writes its
//! containers to `fake-docker-state.json`. It ends when its stdin closes, so
//! it never outlives the test that started it.

use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, HashMap};
use std::env;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The first argument that makes this program the daemon.
const DAEMON_FLAG: &str = "--fake-daemon";

/// The files beside the fake.
const SETTINGS_FILE: &str = "fake-docker.json";
const LOG_FILE: &str = "fake-docker.log";
const STATE_FILE: &str = "fake-docker-state.json";
const PORT_FILE: &str = "fake-docker-daemon.port";

/// The templates the wrapper passes after `--format`.
const CONTEXT_TEMPLATE: &str = "{{.Endpoints.docker.Host}}";
const MACHINE_TEMPLATE: &str = "{{.ConnectionInfo.PodmanSocket.Path}}";
const SERVER_TEMPLATE: &str = "{{json .Server}}";
const LABELS_TEMPLATE: &str = "{{json .Config.Labels}}";
const STATUS_TEMPLATE: &str = "{{.State.Status}}";
const STATE_TEMPLATE: &str = "{{.State}}";

/// The commands that need the daemon.
const SERVER_COMMANDS: [&str; 16] = [
    "build", "buildx", "image", "info", "inspect", "kill", "logs", "port", "ps", "pull", "rm",
    "run", "stats", "stop", "version", "wait",
];

/// The host a Docker client names when it cannot connect and none is set.
const DEFAULT_DOCKER_HOST: &str = "unix:///var/run/docker.sock";

/// The code of a container that was killed, stopped or removed while it ran.
const KILLED: i64 = 137;

/// The characters of an ID that `ps -q` prints.
const SHORT_ID: usize = 12;

/// How often a container's listener looks for a connection, and whether its
/// container still runs.
const ACCEPT_POLL: Duration = Duration::from_millis(10);

/// How often a request that waits (`wait`, `logs -f`, a hang) looks whether
/// its client has gone.
const CLIENT_POLL: Duration = Duration::from_millis(50);

/// How long the daemon waits for a request line, and a container for the
/// head of an HTTP request.
const READ_LIMIT: Duration = Duration::from_secs(10);

/// How many times a file is read or renamed again when the other side holds
/// it (Windows), 10 ms apart.
const FILE_TRIES: u32 = 100;

/// What `stats` prints for any container.
const STATS: &str = "0.50%;10MiB / 1GiB";

/// What a follow prints `container.last_chunk_ms` after the container's end.
const LAST_CHUNK: &str = "last chunk";

/// The most bytes one raw frame carries. A longer write goes in several
/// frames, as a pipe passes a long write on in parts, so the client writes
/// the first bytes once it has read one small frame: a 2 MiB chunk in one
/// frame is about 8 MB of JSON, which the unoptimised client takes seconds
/// to read on a slow machine.
const RAW_FRAME_BYTES: usize = 64 * 1024;

// --- Settings ---

/// The fake's settings, read from `fake-docker.json` by each call and by the
/// daemon at each request. A key the fake does not know is an error, so a
/// misspelt setting fails the test rather than being passed over.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    version: String,
    os: String,
    server_json: Option<String>,
    version_fails: Vec<String>,
    context_host: String,
    context_fails: bool,
    machine_socket: String,
    daemon_down: bool,
    info_fails: bool,
    info_fails_for: Vec<String>,
    buildx: bool,
    build: String,
    build_lines: Vec<String>,
    build_line_count: usize,
    /// Chunks a build writes after its lines, as `container.raw`'s are.
    build_raw: Vec<RawChunk>,
    images: BTreeMap<String, Value>,
    /// `ok`, or `fail`: the label inspect (`image inspect --format {{json
    /// .Config.Labels}}`) fails as an engine that cannot answer, whether
    /// the image is there or not, printing `label_inspect_error`.
    label_inspect: String,
    label_inspect_error: String,
    pull: String,
    /// What a pull that fails prints, line by line, on stderr.
    pull_lines: Vec<String>,
    run_ms: u64,
    run: String,
    /// Chunks `run` writes before it answers, as `container.raw`'s are.
    run_raw: Vec<RawChunk>,
    container: Behaviour,
    port_ms: u64,
    port: String,
    logs_tail: String,
    wait: String,
    wait_delay_ms: u64,
    inspect_status: String,
    stop: String,
    stop_ms: u64,
    rm: String,
    rm_ms: u64,
    containers: Vec<Preset>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            version: "29.0.0".to_owned(),
            os: "linux".to_owned(),
            server_json: None,
            version_fails: Vec::new(),
            context_host: "unix:///fake/docker.sock".to_owned(),
            context_fails: false,
            machine_socket: String::new(),
            daemon_down: false,
            info_fails: false,
            info_fails_for: Vec::new(),
            buildx: true,
            build: "ok".to_owned(),
            build_lines: vec![
                "#1 [internal] load build definition".to_owned(),
                "#2 DONE 0.1s".to_owned(),
            ],
            build_line_count: 0,
            build_raw: Vec::new(),
            images: BTreeMap::new(),
            label_inspect: "ok".to_owned(),
            label_inspect_error: "Error: fake label inspect failed".to_owned(),
            pull: "ok".to_owned(),
            pull_lines: vec!["Error: fake pull failed".to_owned()],
            run_ms: 0,
            run: "ok".to_owned(),
            run_raw: Vec::new(),
            container: Behaviour::default(),
            port_ms: 0,
            port: "docker".to_owned(),
            logs_tail: "ok".to_owned(),
            wait: "ok".to_owned(),
            wait_delay_ms: 0,
            inspect_status: "real".to_owned(),
            stop: "ok".to_owned(),
            stop_ms: 0,
            rm: "ok".to_owned(),
            rm_ms: 0,
            containers: Vec::new(),
        }
    }
}

/// What a container that `run` starts does: the `container` setting, taken
/// when `run` makes it.
#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Behaviour {
    /// `serve`: answers HTTP once `ready_after_ms` has passed, and accepts
    /// and closes before; `never`: always accepts and closes.
    mode: String,
    ready_after_ms: u64,
    /// When set, the container ends this long after it starts, with `code`.
    exit_after_ms: Option<u64>,
    code: i64,
    stdout: Vec<String>,
    stderr: Vec<String>,
    /// How many stdout lines `flood <n>` to add at once after `stdout`.
    flood: usize,
    /// Lines logged on stdout once the first `logs -f` has ended.
    after_follow: Vec<String>,
    /// Chunks logged after the lines, written as they are, with no line end
    /// added.
    raw: Vec<RawChunk>,
    /// When set, a `logs -f` that has seen the container end waits this
    /// long, then prints `last chunk` and ends, as a log whose last line
    /// comes after the engine has reported the end.
    last_chunk_ms: Option<u64>,
}

impl Default for Behaviour {
    fn default() -> Behaviour {
        Behaviour {
            mode: "serve".to_owned(),
            ready_after_ms: 0,
            exit_after_ms: None,
            code: 0,
            stdout: Vec::new(),
            stderr: Vec::new(),
            flood: 0,
            after_follow: Vec::new(),
            raw: Vec::new(),
            last_chunk_ms: None,
        }
    }
}

impl Behaviour {
    /// The lines a new container has logged: `stdout`, the flood, `stderr`,
    /// then the raw chunks.
    fn first_lines(&self) -> Vec<LogLine> {
        let flood = (1..=self.flood).map(|n| format!("flood {n}"));
        let out = self.stdout.iter().cloned().chain(flood).map(LogLine::out);
        let err = self.stderr.iter().map(|text| LogLine {
            err: true,
            text: text.clone(),
            raw: None,
        });
        let raw = self.raw.iter().map(RawChunk::log_line);
        out.chain(err).chain(raw).collect()
    }
}

/// Refuses a raw chunk the fake cannot write: a pipe other than `out` or
/// `err`, or a cut past its end. A cut inside a character is what
/// `split_at` is for.
fn check_raw(chunks: &[RawChunk]) -> Result<(), Refusal> {
    for chunk in chunks {
        if !["out", "err"].contains(&chunk.pipe.as_str()) {
            return Err(unknown_mode("raw pipe", &chunk.pipe));
        }
        if let Some(at) = chunk.split_at
            && at > chunk.text.len()
        {
            return Err(refuse(
                2,
                format!("fake docker: split_at {at} is past the chunk"),
            ));
        }
    }
    Ok(())
}

/// One raw chunk of `container.raw`, `build_raw` or `run_raw`: `text` on
/// `pipe`, `out` or `err`, written as it is; with `split_at`, in two writes
/// `split_ms` apart, cut at that byte.
#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawChunk {
    pipe: String,
    text: String,
    split_at: Option<usize>,
    split_ms: u64,
}

impl RawChunk {
    /// The chunk as a line to write.
    fn log_line(&self) -> LogLine {
        LogLine {
            err: self.pipe == "err",
            text: self.text.clone(),
            raw: Some(RawWrite {
                split_at: self.split_at,
                pause: Duration::from_millis(self.split_ms),
            }),
        }
    }
}

impl Default for RawChunk {
    fn default() -> RawChunk {
        RawChunk {
            pipe: "out".to_owned(),
            text: String::new(),
            split_at: None,
            split_ms: 0,
        }
    }
}

/// A container present when the daemon starts. With no `id` it gets a
/// random one; with no `name`, one made from the ID.
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Preset {
    id: String,
    name: String,
    labels: Value,
    state: String,
    code: Option<i64>,
}

impl Default for Preset {
    fn default() -> Preset {
        Preset {
            id: String::new(),
            name: String::new(),
            labels: Value::Null,
            state: "exited".to_owned(),
            code: None,
        }
    }
}

/// Reads `fake-docker.json`; with none, the defaults.
fn load_settings() -> Result<Settings, String> {
    let path = sibling(SETTINGS_FILE);
    let unreadable =
        |err: &dyn std::fmt::Display| format!("fake docker: cannot read {}: {err}", path.display());
    let mut tries = 0;
    let text = loop {
        match fs::read_to_string(&path) {
            Ok(text) => break text,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Settings::default()),
            Err(err) if tries >= FILE_TRIES => return Err(unreadable(&err)),
            Err(_) => {
                tries += 1;
                thread::sleep(Duration::from_millis(10));
            }
        }
    };
    serde_json::from_str(&text).map_err(|err| unreadable(&err))
}

// --- The client ---

/// The engines the fake answers as.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Engine {
    Docker,
    Podman,
}

impl Engine {
    /// The engine this program answers as: `podman` by its file name, else
    /// `docker`.
    fn own() -> Engine {
        let exe = env::current_exe().expect("the fake's own path");
        match exe.file_stem().and_then(OsStr::to_str) {
            Some("podman") => Engine::Podman,
            _ => Engine::Docker,
        }
    }

    fn from_name(name: &str) -> Option<Engine> {
        match name {
            "docker" => Some(Engine::Docker),
            "podman" => Some(Engine::Podman),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Engine::Docker => "docker",
            Engine::Podman => "podman",
        }
    }

    /// The exit code of an error the engine reports: 1 for Docker, 125 for
    /// Podman.
    fn error_code(self) -> i32 {
        match self {
            Engine::Docker => 1,
            Engine::Podman => 125,
        }
    }

    /// Whether `ps --filter status=<state>` knows the state: Podman does not
    /// know `dead`.
    fn knows_state(self, state: &str) -> bool {
        let known: &[&str] = match self {
            Engine::Docker => &[
                "created",
                "restarting",
                "running",
                "removing",
                "paused",
                "exited",
                "dead",
            ],
            Engine::Podman => &[
                "configured",
                "created",
                "running",
                "stopping",
                "stopped",
                "paused",
                "exited",
                "removing",
                "unknown",
            ],
        };
        known.contains(&state)
    }
}

fn main() {
    let args: Vec<String> = env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if args.first().is_some_and(|arg| arg == DAEMON_FLAG) {
        run_daemon();
    }
    let engine = Engine::own();
    log_call(engine, &args);
    if holds_quoted_template(&args) {
        say("error: template holds a quote");
        process::exit(1);
    }
    let settings = load_settings().unwrap_or_else(|err| {
        say(&err);
        process::exit(3);
    });
    process::exit(client(engine, &settings, &args));
}

/// Appends the call to `fake-docker.log`: the engine, this pid, the
/// arguments and the engine variables, each `null` when unset.
fn log_call(engine: Engine, args: &[String]) {
    let var = |name: &str| {
        env::var_os(name).map_or(Value::Null, |value| {
            Value::from(value.to_string_lossy().into_owned())
        })
    };
    let call = json!({
        "engine": engine.name(),
        "pid": process::id(),
        "args": args,
        "env": {
            "DOCKER_HOST": var("DOCKER_HOST"),
            "CONTAINER_HOST": var("CONTAINER_HOST"),
            "PATH": var("PATH"),
        },
    });
    append(&sibling(LOG_FILE), &format!("{call}\n"));
}

/// Whether the value after a `--format` holds `'` or `"`.
fn holds_quoted_template(args: &[String]) -> bool {
    args.iter().enumerate().any(|(at, arg)| {
        let template = if arg == "--format" {
            args.get(at + 1).map(String::as_str)
        } else {
            arg.strip_prefix("--format=")
        };
        template.is_some_and(|template| template.contains(['\'', '"']))
    })
}

/// A leading `-H <host>` (or `--host <host>`) and the arguments after it.
fn split_host(args: &[String]) -> (Option<&str>, &[String]) {
    match args {
        [flag, host, rest @ ..] if flag == "-H" || flag == "--host" => (Some(host.as_str()), rest),
        _ => (None, args),
    }
}

/// Answers the call as the client: the commands a client answers alone
/// here, the others through the daemon. Gives the exit code.
fn client(engine: Engine, settings: &Settings, args: &[String]) -> i32 {
    let (host, command) = split_host(args);
    let words: Vec<&str> = command.iter().map(String::as_str).collect();
    let console = &mut Console;
    match (engine, words.as_slice()) {
        (_, ["--version"]) => version_flag(engine, settings, console),
        (Engine::Docker, ["context", "inspect", "--format", CONTEXT_TEMPLATE]) => {
            context_inspect(settings, console)
        }
        (Engine::Podman, ["machine", "inspect", "--format", MACHINE_TEMPLATE]) => {
            console.out(&settings.machine_socket);
            0
        }
        (Engine::Docker, ["buildx", "version"]) => buildx_version(engine, settings, console),
        (_, [command, ..]) if SERVER_COMMANDS.contains(command) => {
            forward(engine, settings, args, host)
        }
        (Engine::Docker, ["context", ..]) | (Engine::Podman, ["machine", ..]) => console.fail(
            125,
            &format!("Error: the fake cannot answer {}", words.join(" ")),
        ),
        _ => console.fail(125, "Error: unknown command"),
    }
}

/// `--version`, which fails for the engines in `version_fails`.
fn version_flag(engine: Engine, settings: &Settings, answer: &mut impl Answer) -> i32 {
    if settings
        .version_fails
        .iter()
        .any(|name| name == engine.name())
    {
        return answer.fail(1, &format!("fake {}: --version failed", engine.name()));
    }
    let version = &settings.version;
    match engine {
        Engine::Docker => answer.out(&format!("Docker version {version}, build fake")),
        Engine::Podman => answer.out(&format!("podman version {version}")),
    }
    0
}

/// `context inspect --format {{.Endpoints.docker.Host}}`: `context_host`,
/// or a failure with `context_fails`.
fn context_inspect(settings: &Settings, answer: &mut impl Answer) -> i32 {
    if settings.context_fails {
        return answer.fail(1, "context \"default\": context not found");
    }
    answer.out(&settings.context_host);
    0
}

/// `buildx version`: a version line with `buildx`, else the engine's
/// answer for a command it does not have.
fn buildx_version(engine: Engine, settings: &Settings, answer: &mut impl Answer) -> i32 {
    if !settings.buildx {
        return no_buildx(engine, answer);
    }
    match engine {
        Engine::Docker => answer.out("github.com/docker/buildx v0.30.0 fake"),
        Engine::Podman => answer.out("buildah 1.42.0 fake"),
    }
    0
}

/// The answer to a `buildx` command without `buildx`.
fn no_buildx(engine: Engine, answer: &mut impl Answer) -> i32 {
    match engine {
        Engine::Docker => answer.fail(1, "docker: 'buildx' is not a docker command."),
        Engine::Podman => answer.fail(125, "Error: unrecognized command `podman buildx`"),
    }
}

/// The engine's text when it cannot reach its daemon, with its exit code.
fn cannot_connect(engine: Engine, host: &str, answer: &mut impl Answer) -> i32 {
    match engine {
        Engine::Docker => answer.fail(
            1,
            &format!(
                "Cannot connect to the Docker daemon at {host}. Is the docker daemon running?"
            ),
        ),
        Engine::Podman => {
            answer.err(
                "Cannot connect to Podman. Please verify your connection to the Linux system \
                 using `podman system connection list`, or try `podman machine init` and \
                 `podman machine start` to manage a new Linux VM",
            );
            answer.fail(
                125,
                "Error: unable to connect to Podman socket: connection refused",
            )
        }
    }
}

/// Sends the call to the daemon and prints its frames as they come. Gives
/// the code of its exit frame; with no daemon, or `daemon_down`, the
/// cannot-connect answer.
fn forward(engine: Engine, settings: &Settings, args: &[String], host: Option<&str>) -> i32 {
    let docker_host = host.map(str::to_owned).unwrap_or_else(|| {
        env::var("DOCKER_HOST")
            .ok()
            .filter(|host| !host.is_empty())
            .unwrap_or_else(|| DEFAULT_DOCKER_HOST.to_owned())
    });
    let stream = (!settings.daemon_down).then(connect).flatten();
    let Some(mut stream) = stream else {
        return cannot_connect(engine, &docker_host, &mut Console);
    };
    let request = json!({"engine": engine.name(), "args": args});
    if stream.write_all(format!("{request}\n").as_bytes()).is_err() {
        return cannot_connect(engine, &docker_host, &mut Console);
    }
    for line in BufReader::new(&stream).lines() {
        let Ok(line) = line else { break };
        let frame: Frame = serde_json::from_str(&line).unwrap_or_default();
        if let Some(text) = frame.out {
            Console.out(&text);
        } else if let Some(text) = frame.err {
            Console.err(&text);
        } else if let Some(bytes) = frame.raw {
            Console::raw(frame.pipe.as_deref() == Some("err"), &bytes);
        } else if let Some(code) = frame.exit {
            return i32::try_from(code).unwrap_or(125);
        }
    }
    say("Error: lost the connection to the fake daemon");
    125
}

/// One frame of the daemon's answer, as the client reads it.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Frame {
    out: Option<String>,
    err: Option<String>,
    raw: Option<Vec<u8>>,
    pipe: Option<String>,
    exit: Option<i64>,
}

/// A connection to the daemon at the port in its port file, if it answers.
fn connect() -> Option<TcpStream> {
    let port: u16 = fs::read_to_string(sibling(PORT_FILE))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    TcpStream::connect((Ipv4Addr::LOCALHOST, port)).ok()
}

/// Where an answer goes: the console for the client's own answers, the
/// connection for the daemon's.
trait Answer {
    /// Writes a line on stdout.
    fn out(&mut self, line: &str);

    /// Writes a line on stderr.
    fn err(&mut self, line: &str);

    /// Writes `line` on stderr and gives `code`, for an answer that fails.
    fn fail(&mut self, code: i32, line: &str) -> i32 {
        self.err(line);
        code
    }
}

/// The client's own stdout and stderr.
struct Console;

impl Console {
    /// Writes `bytes` as they are on stdout, or on stderr when `err`.
    fn raw(err: bool, bytes: &[u8]) {
        if err {
            let _ = io::stderr().write_all(bytes);
        } else {
            let mut stdout = io::stdout();
            let _ = stdout.write_all(bytes);
            let _ = stdout.flush();
        }
    }
}

impl Answer for Console {
    fn out(&mut self, line: &str) {
        let mut stdout = io::stdout();
        let _ = stdout.write_all(format!("{line}\n").as_bytes());
        let _ = stdout.flush();
    }

    fn err(&mut self, line: &str) {
        say(line);
    }
}

// --- The daemon ---

/// The daemon's containers and images, which its request threads and
/// container threads share.
struct Daemon {
    state_file: PathBuf,
    state: Mutex<State>,
    changed: Condvar,
}

impl Daemon {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What `look` gives from the state.
    fn read<R>(&self, look: impl FnOnce(&State) -> R) -> R {
        look(&self.lock())
    }

    /// Changes the state with `edit`, writes the containers to
    /// `fake-docker-state.json`, and wakes the requests that wait.
    fn change<R>(&self, edit: impl FnOnce(&mut State) -> R) -> R {
        let mut state = self.lock();
        let result = edit(&mut state);
        let listing = Value::from(
            state
                .containers
                .iter()
                .map(Container::json)
                .collect::<Vec<_>>(),
        );
        if let Err(err) = write_atomically(&self.state_file, &listing.to_string()) {
            say(&format!(
                "fake daemon: cannot write {}: {err}",
                self.state_file.display()
            ));
        }
        self.changed.notify_all();
        result
    }

    /// Waits for a change, for at most [`CLIENT_POLL`].
    fn pause(&self) {
        let state = self.lock();
        let _ = self.changed.wait_timeout(state, CLIENT_POLL);
    }
}

/// The daemon's containers, newest last, and the images it has built or
/// pulled.
#[derive(Default)]
struct State {
    containers: Vec<Container>,
    /// The images built or pulled, by full name, with their labels. They
    /// stand before the settings' `images`.
    images: BTreeMap<String, Value>,
    /// The last code of each removed container, by ID, for a `wait` that
    /// looks after the removal.
    removed: HashMap<String, Option<i64>>,
}

impl State {
    /// The container a name, an ID or the start of an ID names.
    fn position(&self, reference: &str) -> Option<usize> {
        let exact = self
            .containers
            .iter()
            .position(|c| c.id == reference || c.name == reference);
        let hex = !reference.is_empty() && reference.bytes().all(|b| b.is_ascii_hexdigit());
        exact.or_else(|| {
            hex.then(|| {
                self.containers
                    .iter()
                    .position(|c| c.id.starts_with(reference))
            })
            .flatten()
        })
    }

    fn find(&self, reference: &str) -> Option<&Container> {
        self.position(reference).map(|at| &self.containers[at])
    }

    /// The code kept for a removed container that an ID or the start of an
    /// ID names, when it had one.
    fn removed_code(&self, reference: &str) -> Option<i64> {
        let hex = !reference.is_empty() && reference.bytes().all(|b| b.is_ascii_hexdigit());
        self.removed
            .iter()
            .find(|(id, _)| *id == reference || (hex && id.starts_with(reference)))
            .and_then(|(_, code)| *code)
    }

    /// The container with exactly this ID.
    fn by_id(&self, id: &str) -> Option<&Container> {
        self.containers.iter().find(|c| c.id == id)
    }

    fn by_id_mut(&mut self, id: &str) -> Option<&mut Container> {
        self.containers.iter_mut().find(|c| c.id == id)
    }

    /// The labels of the image `name` (`null` or an object), if it is
    /// there: built or pulled, or in the settings' `images`.
    fn image(&self, settings: &Settings, name: &str) -> Option<Value> {
        let name = full_image_name(name);
        self.images.get(&name).cloned().or_else(|| {
            settings
                .images
                .iter()
                .find(|(present, _)| full_image_name(present) == name)
                .map(|(_, labels)| labels.clone())
        })
    }

    /// Ends the running container `reference` names with `code`, and removes
    /// it when `run` gave it `--rm`, keeping its code.
    /// Says whether it ran; `None` when there is no such container.
    fn end(&mut self, reference: &str, code: i64) -> Option<bool> {
        let at = self.position(reference)?;
        let ran = self.containers[at].end(code);
        if ran && self.containers[at].auto_remove {
            let container = self.containers.remove(at);
            self.removed.insert(container.id, container.code);
        }
        Some(ran)
    }

    /// Removes the container `reference` names; with `force` a running one
    /// too, which ends with 137 first.
    fn remove(&mut self, reference: &str, force: bool) -> Removal {
        let Some(at) = self.position(reference) else {
            return Removal::Missing;
        };
        if self.containers[at].state == RunState::Running {
            if !force {
                return Removal::Running;
            }
            self.containers[at].end(KILLED);
        }
        let container = self.containers.remove(at);
        self.removed.insert(container.id, container.code);
        Removal::Removed
    }
}

/// What `rm` found.
enum Removal {
    Removed,
    Missing,
    Running,
}

/// A container's state, as Docker writes it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RunState {
    Created,
    Running,
    Exited,
    Dead,
}

impl RunState {
    fn parse(text: &str) -> Option<RunState> {
        match text {
            "created" => Some(RunState::Created),
            "running" => Some(RunState::Running),
            "exited" => Some(RunState::Exited),
            "dead" => Some(RunState::Dead),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            RunState::Created => "created",
            RunState::Running => "running",
            RunState::Exited => "exited",
            RunState::Dead => "dead",
        }
    }
}

/// One line a container logged, and on which pipe; or a raw chunk, written
/// as it is.
#[derive(Clone)]
struct LogLine {
    err: bool,
    text: String,
    /// How a raw chunk is written; `None` for a line.
    raw: Option<RawWrite>,
}

impl LogLine {
    fn out(text: String) -> LogLine {
        LogLine {
            err: false,
            text,
            raw: None,
        }
    }
}

/// How a raw chunk is written: in one write, or cut at the byte `split_at`
/// into two, `pause` apart.
#[derive(Clone, Copy)]
struct RawWrite {
    split_at: Option<usize>,
    pause: Duration,
}

/// One fake container.
struct Container {
    id: String,
    name: String,
    labels: Value,
    image: String,
    state: RunState,
    host_port: Option<u16>,
    /// The container port `-p` published.
    published: Option<u16>,
    code: Option<i64>,
    /// The connections its listener has accepted.
    requests: u64,
    logs: Vec<LogLine>,
    after_follow: Vec<String>,
    /// Whether a `logs -f` has ended, which logs `after_follow`.
    followed: bool,
    /// Whether `run` gave it `--rm`, which removes it once it ends.
    auto_remove: bool,
    /// How long a follow that has seen its end waits to print `last chunk`.
    last_chunk: Option<Duration>,
}

impl Container {
    /// Ends a running container with `code`, and says whether it ran.
    fn end(&mut self, code: i64) -> bool {
        let running = self.state == RunState::Running;
        if running {
            self.state = RunState::Exited;
            self.code = Some(code);
        }
        running
    }

    fn ended(&self) -> bool {
        matches!(self.state, RunState::Exited | RunState::Dead)
    }

    /// Whether it has the label `<key>=<value>`, or `<key>` with any value.
    fn has_label(&self, filter: &str) -> bool {
        let (key, value) = match filter.split_once('=') {
            Some((key, value)) => (key, Some(value)),
            None => (filter, None),
        };
        self.labels
            .get(key)
            .is_some_and(|found| value.is_none_or(|value| found.as_str() == Some(value)))
    }

    /// `ps --format {{.State}}`: Docker's state, or Podman 3's text.
    fn state_text(&self, engine: Engine) -> String {
        match (engine, self.state) {
            (Engine::Docker, state) => state.as_str().to_owned(),
            (Engine::Podman, RunState::Created) => "Created".to_owned(),
            (Engine::Podman, RunState::Running) => "Up 5 minutes ago".to_owned(),
            (Engine::Podman, RunState::Exited | RunState::Dead) => {
                format!("Exited ({}) 5 minutes ago", self.code.unwrap_or(0))
            }
        }
    }

    /// Logs `after_follow` the first time a `logs -f` ends.
    fn follow_ended(&mut self) {
        if !self.followed {
            self.followed = true;
            let lines = self.after_follow.iter().cloned().map(LogLine::out);
            self.logs.extend(lines);
        }
    }

    /// Its entry in `fake-docker-state.json`.
    fn json(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "labels": self.labels,
            "image": self.image,
            "state": self.state.as_str(),
            "host_port": self.host_port,
            "code": self.code,
            "requests": self.requests,
        })
    }
}

/// Runs the daemon until its stdin closes.
fn run_daemon() -> ! {
    end_with_stdin();
    let started = load_settings().and_then(|settings| preset_state(&settings));
    let state = started.unwrap_or_else(|err| {
        say(&err);
        process::exit(3);
    });
    let daemon = Arc::new(Daemon {
        state_file: sibling(STATE_FILE),
        state: Mutex::new(state),
        changed: Condvar::new(),
    });
    daemon.change(|_| ());
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap_or_else(|err| {
        say(&format!("fake daemon: cannot listen: {err}"));
        process::exit(3);
    });
    let port = listener.local_addr().map(|addr| addr.port()).unwrap_or(0);
    if let Err(err) = write_atomically(&sibling(PORT_FILE), &port.to_string()) {
        say(&format!("fake daemon: cannot write its port: {err}"));
        process::exit(3);
    }
    for stream in listener.incoming().flatten() {
        let daemon = Arc::clone(&daemon);
        thread::spawn(move || serve_request(&daemon, stream));
    }
    process::exit(0);
}

/// Ends the daemon when its stdin closes. The fixture holds the other end,
/// so the daemon ends with the test even when nothing kills it.
fn end_with_stdin() {
    thread::spawn(|| {
        let mut buffer = [0_u8; 64];
        while matches!(io::stdin().read(&mut buffer), Ok(n) if n > 0) {}
        process::exit(0);
    });
}

/// The containers of the `containers` setting.
fn preset_state(settings: &Settings) -> Result<State, String> {
    let mut state = State::default();
    for preset in &settings.containers {
        let run_state = RunState::parse(&preset.state)
            .ok_or_else(|| format!("fake daemon: unknown container state {}", preset.state))?;
        let id = if preset.id.is_empty() {
            random_id()
        } else {
            preset.id.clone()
        };
        let name = if preset.name.is_empty() {
            default_name(&id)
        } else {
            preset.name.clone()
        };
        let ended = matches!(run_state, RunState::Exited | RunState::Dead);
        state.containers.push(Container {
            id,
            name,
            labels: preset.labels.clone(),
            image: String::new(),
            state: run_state,
            host_port: None,
            published: None,
            code: preset.code.or(ended.then_some(0)),
            requests: 0,
            logs: Vec::new(),
            after_follow: Vec::new(),
            followed: false,
            auto_remove: false,
            last_chunk: None,
        });
    }
    Ok(state)
}

/// One request to the daemon: its line, then the answer's frames.
#[derive(Deserialize)]
struct Request {
    engine: String,
    args: Vec<String>,
}

/// Reads one request from `stream` and answers it.
fn serve_request(daemon: &Arc<Daemon>, stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(READ_LIMIT));
    let mut line = String::new();
    let read = BufReader::new(&stream).read_line(&mut line);
    let _ = stream.set_read_timeout(None);
    let mut reply = Reply {
        stream,
        closed: false,
    };
    if read.is_err() {
        return;
    }
    let request = serde_json::from_str::<Request>(&line)
        .ok()
        .and_then(|request| {
            Engine::from_name(&request.engine).map(|engine| (engine, request.args))
        });
    let code = match (request, load_settings()) {
        (_, Err(err)) => reply.fail(3, &err),
        (None, _) => reply.fail(2, "fake daemon: cannot read the request"),
        (Some((engine, args)), Ok(settings)) => {
            let mut call = Call {
                daemon,
                settings: &settings,
                engine,
                reply: &mut reply,
            };
            answer(&mut call, &args)
        }
    };
    reply.exit(code);
}

/// The connection to a client, which the daemon answers in frames.
struct Reply {
    stream: TcpStream,
    /// Whether the client is known to have gone.
    closed: bool,
}

impl Reply {
    fn send(&mut self, frame: &Value) {
        self.send_text(&frame.to_string());
    }

    /// Sends one frame, already written as JSON.
    fn send_text(&mut self, frame: &str) {
        if !self.closed
            && self
                .stream
                .write_all(format!("{frame}\n").as_bytes())
                .is_err()
        {
            self.closed = true;
        }
    }

    /// Sends `bytes` as raw frames of at most [`RAW_FRAME_BYTES`], which the
    /// client writes on stdout, or on stderr when `err`, as they are.
    fn raw_frames(&mut self, err: bool, bytes: &[u8]) {
        for part in bytes.chunks(RAW_FRAME_BYTES) {
            let frame = RawFrame {
                raw: part,
                pipe: if err { "err" } else { "out" },
            };
            match serde_json::to_string(&frame) {
                Ok(frame) => self.send_text(&frame),
                Err(err) => say(&format!("fake daemon: cannot write a raw frame: {err}")),
            }
        }
    }

    fn exit(&mut self, code: i32) {
        self.send(&json!({"exit": code}));
    }

    /// Writes a container's log line on its own pipe, or its raw chunk as
    /// it is, cut in two writes when it has a `split_at`.
    fn line(&mut self, line: &LogLine) {
        match line.raw {
            Some(write) => {
                let bytes = line.text.as_bytes();
                let (first, rest) = bytes.split_at(write.split_at.unwrap_or(bytes.len()));
                self.raw_frames(line.err, first);
                if !rest.is_empty() {
                    thread::sleep(write.pause);
                    self.raw_frames(line.err, rest);
                }
            }
            None if line.err => self.err(&line.text),
            None => self.out(&line.text),
        }
    }

    /// Whether the client has gone: its end of the connection is closed,
    /// as when it was killed. It sends nothing after its request.
    fn gone(&mut self) -> bool {
        if !self.closed {
            let mut byte = [0_u8; 1];
            self.closed = self.stream.set_nonblocking(true).is_err()
                || match self.stream.peek(&mut byte) {
                    Ok(n) => n == 0,
                    Err(err) => err.kind() != ErrorKind::WouldBlock,
                };
            let _ = self.stream.set_nonblocking(false);
        }
        self.closed
    }

    /// Answers nothing until the client has gone.
    fn hang(&mut self) {
        while !self.gone() {
            thread::sleep(CLIENT_POLL);
        }
    }

    /// Waits `pause`, or until the client has gone, and says whether it is
    /// still there.
    fn pause_while_there(&mut self, pause: Duration) -> bool {
        let deadline = Instant::now() + pause;
        while !self.gone() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            thread::sleep(left.min(CLIENT_POLL));
        }
        false
    }
}

/// A raw frame: bytes the client writes on its `pipe` as they are.
#[derive(Serialize)]
struct RawFrame<'a> {
    raw: &'a [u8],
    pipe: &'static str,
}

impl Answer for Reply {
    fn out(&mut self, line: &str) {
        self.send(&json!({"out": line}));
    }

    fn err(&mut self, line: &str) {
        self.send(&json!({"err": line}));
    }
}

/// What a request's answer needs.
struct Call<'a> {
    daemon: &'a Arc<Daemon>,
    settings: &'a Settings,
    engine: Engine,
    reply: &'a mut Reply,
}

/// An answer that fails: its stderr line and exit code.
struct Refusal {
    code: i32,
    text: String,
}

fn refuse(code: i32, text: impl Into<String>) -> Refusal {
    Refusal {
        code,
        text: text.into(),
    }
}

/// An exit code, or a refusal.
type Answered = Result<i32, Refusal>;

/// Answers one server command. Gives the exit code.
fn answer(call: &mut Call, args: &[String]) -> i32 {
    let (host, command) = split_host(args);
    let words: Vec<&str> = command.iter().map(String::as_str).collect();
    let answered = match words.as_slice() {
        ["info"] => Ok(info(call, host)),
        ["version", rest @ ..] => server_version(call, rest),
        ["buildx", "version"] => Ok(buildx_version(call.engine, call.settings, call.reply)),
        ["buildx", "build", rest @ ..] => build(call, rest, true),
        ["build", rest @ ..] => build(call, rest, false),
        ["image", "inspect", rest @ ..] => image_inspect(call, rest),
        ["pull", rest @ ..] => pull(call, rest),
        ["run", rest @ ..] => run(call, rest),
        ["port", rest @ ..] => port(call, rest),
        ["logs", rest @ ..] => logs(call, rest),
        ["wait", rest @ ..] => wait(call, rest),
        ["inspect", rest @ ..] => inspect(call, rest),
        ["stop", rest @ ..] => stop(call, rest),
        ["rm", rest @ ..] => rm(call, rest),
        ["kill", rest @ ..] => kill(call, rest),
        ["ps", rest @ ..] => ps(call, rest),
        ["stats", rest @ ..] => stats(call, rest),
        _ => Err(refuse(125, "Error: unknown command")),
    };
    answered.unwrap_or_else(|refusal| call.reply.fail(refusal.code, &refusal.text))
}

// --- Reading a command's flags ---

/// A flag a command takes: its long name, its short one, and whether a
/// value follows it.
struct Flag {
    long: &'static str,
    short: Option<&'static str>,
    value: bool,
}

const fn switch(long: &'static str, short: Option<&'static str>) -> Flag {
    Flag {
        long,
        short,
        value: false,
    }
}

const fn valued(long: &'static str, short: Option<&'static str>) -> Flag {
    Flag {
        long,
        short,
        value: true,
    }
}

const FORMAT: Flag = valued("--format", Some("-f"));
const PLATFORM: Flag = valued("--platform", None);
const BUILD_FLAGS: &[Flag] = &[
    PLATFORM,
    switch("--pull", None),
    valued("--progress", None),
    valued("--label", None),
    valued("--tag", Some("-t")),
];
const BUILDX_FLAGS: &[Flag] = &[
    PLATFORM,
    switch("--load", None),
    switch("--pull", None),
    valued("--progress", None),
    valued("--label", None),
    valued("--tag", Some("-t")),
];
const RUN_FLAGS: &[Flag] = &[
    switch("--detach", Some("-d")),
    switch("--rm", None),
    valued("--pull", None),
    valued("--label", Some("-l")),
    valued("--name", None),
    valued("--publish", Some("-p")),
    valued("--volume", Some("-v")),
    valued("--env", Some("-e")),
];
const LOGS_FLAGS: &[Flag] = &[switch("--follow", Some("-f")), valued("--tail", Some("-n"))];
const STOP_FLAGS: &[Flag] = &[valued("--time", Some("-t"))];
const RM_FLAGS: &[Flag] = &[switch("--force", Some("-f"))];
const PS_FLAGS: &[Flag] = &[
    switch("--all", Some("-a")),
    switch("--quiet", Some("-q")),
    valued("--filter", Some("-f")),
    valued("--format", None),
];
const STATS_FLAGS: &[Flag] = &[switch("--no-stream", None), valued("--format", None)];

/// A command's arguments read against its flags: each flag by its long name
/// with its value, and the other arguments in order.
struct Parsed<'a> {
    flags: Vec<(&'static str, Option<&'a str>)>,
    rest: Vec<&'a str>,
}

impl<'a> Parsed<'a> {
    fn has(&self, long: &str) -> bool {
        self.flags.iter().any(|(name, _)| *name == long)
    }

    /// The flag's last value.
    fn value(&self, long: &str) -> Option<&'a str> {
        self.values(long).pop()
    }

    fn values(&self, long: &str) -> Vec<&'a str> {
        self.flags
            .iter()
            .filter(|(name, _)| *name == long)
            .filter_map(|(_, value)| *value)
            .collect()
    }

    /// The one argument that is not a flag.
    fn one(&self, command: &str) -> Result<&'a str, Refusal> {
        match self.rest[..] {
            [only] => Ok(only),
            _ => Err(refuse(
                125,
                format!(
                    "Error: {command} needs exactly one argument, not {:?}",
                    self.rest
                ),
            )),
        }
    }

    /// Refuses arguments that are not flags.
    fn none(&self, command: &str) -> Result<(), Refusal> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(refuse(
                125,
                format!("Error: {command} takes no argument, not {:?}", self.rest),
            ))
        }
    }
}

/// Reads `args` against `known`, as a real engine does: a flag it does not
/// know is refused. A value comes as the next argument or after `=`. With
/// `stop_at_operand`, the first argument that is not a flag ends the flags,
/// as `run`'s image does.
fn parse<'a>(
    args: &[&'a str],
    known: &[Flag],
    stop_at_operand: bool,
) -> Result<Parsed<'a>, Refusal> {
    let mut parsed = Parsed {
        flags: Vec::new(),
        rest: Vec::new(),
    };
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        if !arg.starts_with('-') || arg == "-" {
            parsed.rest.push(arg);
            if stop_at_operand {
                parsed.rest.extend(args.by_ref());
            }
            continue;
        }
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value)),
            _ => (arg, None),
        };
        let Some(flag) = known
            .iter()
            .find(|flag| flag.long == name || flag.short == Some(name))
        else {
            return Err(refuse(125, format!("Error: unknown flag: {name}")));
        };
        let value = match (flag.value, inline) {
            (false, None) => None,
            (false, Some(_)) => return Err(refuse(125, format!("Error: {name} takes no value"))),
            (true, Some(value)) => Some(value),
            (true, None) => Some(
                args.next()
                    .ok_or_else(|| refuse(125, format!("Error: flag needs an argument: {name}")))?,
            ),
        };
        parsed.flags.push((flag.long, value));
    }
    Ok(parsed)
}

// --- Server commands ---

/// `info`, and `-H <pipe> info`: the cannot-connect answer with
/// `info_fails`, or for a host in `info_fails_for`.
fn info(call: &mut Call, host: Option<&str>) -> i32 {
    let settings = call.settings;
    let refused_host = host.is_some_and(|host| settings.info_fails_for.iter().any(|h| h == host));
    if settings.info_fails || refused_host {
        return cannot_connect(call.engine, host.unwrap_or(DEFAULT_DOCKER_HOST), call.reply);
    }
    let reply = &mut *call.reply;
    match call.engine {
        Engine::Docker => {
            reply.out(&format!("Server Version: {}", settings.version));
            reply.out(&format!("OSType: {}", settings.os));
        }
        Engine::Podman => {
            reply.out("host:");
            reply.out(&format!("  os: {}", settings.os));
            reply.out("version:");
            reply.out(&format!("  Version: {}", settings.version));
        }
    }
    0
}

/// `version --format {{json .Server}}`: `server_json` as it is, or a
/// server with `version` and `os`.
fn server_version(call: &mut Call, args: &[&str]) -> Answered {
    let parsed = parse(args, &[FORMAT], false)?;
    parsed.none("version")?;
    match parsed.value("--format") {
        Some(SERVER_TEMPLATE) => {}
        other => return Err(unanswered_template(other)),
    }
    let settings = call.settings;
    let server = settings.server_json.clone().unwrap_or_else(|| {
        json!({
            "Platform": {"Name": "Fake Engine"},
            "Version": settings.version,
            "ApiVersion": "1.52",
            "Os": settings.os,
            "Arch": "amd64",
            "KernelVersion": "fake",
        })
        .to_string()
    });
    call.reply.out(&server);
    Ok(0)
}

/// `build` and `buildx build`: `build_lines` and the
/// `build_line_count` steps on stderr, the `build_raw` chunks, then what
/// `build` says. A build that works adds the image `-t` names with its
/// `--label`s, unless its client has gone, which cancels it.
fn build(call: &mut Call, args: &[&str], buildx: bool) -> Answered {
    if buildx && !call.settings.buildx {
        return Ok(no_buildx(call.engine, call.reply));
    }
    let parsed = parse(args, if buildx { BUILDX_FLAGS } else { BUILD_FLAGS }, false)?;
    let context = Path::new(parsed.one("build")?);
    let image = parsed
        .value("--tag")
        .ok_or_else(|| refuse(125, "Error: the fake builds only with -t"))?;
    let dockerfile = context.join("Dockerfile");
    if !dockerfile.is_file() {
        return Err(refuse(
            1,
            format!(
                "ERROR: failed to read dockerfile: open {}: no such file",
                dockerfile.display()
            ),
        ));
    }
    let mode = call.settings.build.as_str();
    if !["ok", "fail", "hang"].contains(&mode) {
        return Err(unknown_mode("build", mode));
    }
    check_raw(&call.settings.build_raw)?;
    for line in &call.settings.build_lines {
        call.reply.err(line);
    }
    for step in 1..=call.settings.build_line_count {
        call.reply.err(&format!(
            "#9 [{step}/{}] RUN step {step}",
            call.settings.build_line_count
        ));
    }
    for chunk in &call.settings.build_raw {
        call.reply.line(&chunk.log_line());
    }
    match mode {
        "fail" => Ok(1),
        "hang" => {
            call.reply.hang();
            Ok(0)
        }
        _ => {
            if !call.reply.gone() {
                let labels = label_object(&parsed.values("--label"));
                call.daemon
                    .change(|state| state.images.insert(full_image_name(image), labels));
            }
            Ok(0)
        }
    }
}

/// `image inspect <image>` and `image inspect --format {{json
/// .Config.Labels}} <image>`: the image's details or its labels;
/// an image that is not there fails as on each engine. With `label_inspect:
/// "fail"`, the labels' inspect prints `label_inspect_error` and fails as
/// that engine's does, 1 for Docker and 125 for Podman.
fn image_inspect(call: &mut Call, args: &[&str]) -> Answered {
    let parsed = parse(args, &[FORMAT], false)?;
    let image = parsed.one("image inspect")?;
    let mode = call.settings.label_inspect.as_str();
    if !["ok", "fail"].contains(&mode) {
        return Err(unknown_mode("label_inspect", mode));
    }
    if mode == "fail" && parsed.value("--format") == Some(LABELS_TEMPLATE) {
        let code = match call.engine {
            Engine::Docker => 1,
            Engine::Podman => 125,
        };
        return Err(refuse(code, call.settings.label_inspect_error.clone()));
    }
    let labels = call.daemon.read(|state| state.image(call.settings, image));
    let Some(labels) = labels else {
        return Err(match call.engine {
            Engine::Docker => refuse(
                1,
                format!("Error response from daemon: No such image: {image}"),
            ),
            Engine::Podman => refuse(125, format!("Error: {image}: image not known")),
        });
    };
    match parsed.value("--format") {
        None => {
            let details =
                json!([{"RepoTags": [full_image_name(image)], "Config": {"Labels": labels}}]);
            call.reply.out(&details.to_string());
        }
        Some(LABELS_TEMPLATE) => call.reply.out(&labels.to_string()),
        other => return Err(unanswered_template(other)),
    }
    Ok(0)
}

/// `pull --platform <P> <image>`: what `pull` says. A pull that works
/// adds the image with `null` labels; one that fails prints `pull_lines` on
/// stderr, exactly, and exits 1.
fn pull(call: &mut Call, args: &[&str]) -> Answered {
    let parsed = parse(args, &[PLATFORM], false)?;
    let image = full_image_name(parsed.one("pull")?);
    match call.settings.pull.as_str() {
        "ok" => {
            call.reply.out(&format!("Pulling {image}"));
            call.daemon
                .change(|state| state.images.insert(image.clone(), Value::Null));
            call.reply.out(&format!("Downloaded {image}"));
            Ok(0)
        }
        "fail" => {
            for line in &call.settings.pull_lines {
                call.reply.err(line);
            }
            Ok(1)
        }
        "hang" => {
            call.reply.out(&format!("Pulling {image}"));
            call.reply.hang();
            Ok(0)
        }
        other => Err(unknown_mode("pull", other)),
    }
}

/// The `run` modes.
const RUN_MODES: [&str; 6] = ["ok", "fail", "hang", "hang_created", "no_id", "warn"];

/// What one `run` asks for.
struct NewContainer<'a> {
    name: Option<&'a str>,
    labels: Value,
    image: &'a str,
    published: Option<Publish>,
    auto_remove: bool,
}

/// `-p <ip>:<host port>:<container port>`, with the host port 0 when it is
/// empty, so the daemon picks one.
#[derive(Clone, Copy)]
struct Publish {
    host_port: u16,
    container_port: u16,
}

fn publish_spec(spec: &str) -> Result<Publish, Refusal> {
    let invalid = || refuse(125, format!("Error: invalid publish spec {spec}"));
    let mut parts = spec.rsplitn(3, ':');
    let container = parts.next().unwrap_or_default();
    let host = parts.next().unwrap_or_default();
    let container_port = container
        .strip_suffix("/tcp")
        .unwrap_or(container)
        .parse()
        .map_err(|_| invalid())?;
    let host_port = if host.is_empty() {
        0
    } else {
        host.parse().map_err(|_| invalid())?
    };
    Ok(Publish {
        host_port,
        container_port,
    })
}

/// `run -d ... <image>`: after `run_ms`, the `run_raw` chunks,
/// then what `run` says. The image must be there, as `--pull never` asks. A
/// container run with `--rm` is removed once it ends, its code kept.
fn run(call: &mut Call, args: &[&str]) -> Answered {
    let parsed = parse(args, RUN_FLAGS, true)?;
    let Some(&image) = parsed.rest.first() else {
        return Err(refuse(125, "Error: run needs an image"));
    };
    if !parsed.has("--detach") {
        return Err(refuse(125, "Error: the fake runs containers only with -d"));
    }
    if let Some(policy) = parsed.value("--pull")
        && !["always", "missing", "never", "newer"].contains(&policy)
    {
        return Err(refuse(125, format!("Error: invalid pull policy {policy}")));
    }
    let published = parsed.value("--publish").map(publish_spec).transpose()?;
    let mode = call.settings.run.as_str();
    if !RUN_MODES.contains(&mode) {
        return Err(unknown_mode("run", mode));
    }
    let behaviour = &call.settings.container;
    if !["serve", "never"].contains(&behaviour.mode.as_str()) {
        return Err(unknown_mode("container", &behaviour.mode));
    }
    check_raw(&behaviour.raw)?;
    check_raw(&call.settings.run_raw)?;
    if call
        .daemon
        .read(|state| state.image(call.settings, image))
        .is_none()
    {
        return Err(refuse(125, format!("Error: No such image: {image}")));
    }
    thread::sleep(Duration::from_millis(call.settings.run_ms));
    for chunk in &call.settings.run_raw {
        call.reply.line(&chunk.log_line());
    }
    let new = NewContainer {
        name: parsed.value("--name"),
        labels: label_object(&parsed.values("--label")),
        image,
        published,
        auto_remove: parsed.has("--rm"),
    };
    match mode {
        "fail" => Err(refuse(125, "Error: fake run failed")),
        "hang" => {
            call.reply.hang();
            Ok(0)
        }
        "hang_created" => {
            create(call, &new, false)?;
            call.reply.hang();
            Ok(0)
        }
        "no_id" => {
            create(call, &new, true)?;
            call.reply.out("not an id");
            Ok(0)
        }
        "warn" => {
            let id = create(call, &new, true)?;
            call.reply.out("WARNING: fake warning\r");
            call.reply.out(&format!("{id}\r"));
            Ok(0)
        }
        _ => {
            let id = create(call, &new, true)?;
            call.reply.out(&id);
            Ok(0)
        }
    }
}

/// Makes a container, `created`, or `running` with its lines logged, its
/// listener on the published port and its end timer. Gives its ID.
fn create(call: &mut Call, new: &NewContainer, running: bool) -> Result<String, Refusal> {
    let behaviour = call.settings.container.clone();
    let listener = match new.published {
        Some(publish) if running => Some(
            TcpListener::bind((Ipv4Addr::LOCALHOST, publish.host_port))
                .map_err(|err| refuse(125, format!("Error: cannot publish the port: {err}")))?,
        ),
        _ => None,
    };
    let id = random_id();
    let name = new.name.map_or_else(|| default_name(&id), str::to_owned);
    let container = Container {
        id: id.clone(),
        name: name.clone(),
        labels: new.labels.clone(),
        image: new.image.to_owned(),
        state: if running {
            RunState::Running
        } else {
            RunState::Created
        },
        host_port: listener
            .as_ref()
            .and_then(|listener| listener.local_addr().ok())
            .map(|addr| addr.port()),
        published: new.published.map(|publish| publish.container_port),
        code: None,
        requests: 0,
        logs: if running {
            behaviour.first_lines()
        } else {
            Vec::new()
        },
        after_follow: behaviour.after_follow.clone(),
        followed: false,
        auto_remove: new.auto_remove,
        last_chunk: behaviour.last_chunk_ms.map(Duration::from_millis),
    };
    let added = call.daemon.change(|state| {
        let free = state.containers.iter().all(|c| c.name != name);
        if free {
            state.containers.push(container);
        }
        free
    });
    if !added {
        return Err(refuse(
            125,
            format!("Error: the container name \"{name}\" is already in use"),
        ));
    }
    if running {
        let started = Instant::now();
        if let Some(listener) = listener {
            let (daemon, id, behaviour) = (Arc::clone(call.daemon), id.clone(), behaviour.clone());
            thread::spawn(move || listen(&daemon, &id, &listener, &behaviour, started));
        }
        if let Some(after) = behaviour.exit_after_ms {
            let (daemon, id, code) = (Arc::clone(call.daemon), id.clone(), behaviour.code);
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(after));
                daemon.change(|state| state.end(&id, code));
            });
        }
    }
    Ok(id)
}

/// A running container's host port: counts each connection it accepts,
/// answers HTTP once ready in `serve` mode, and closes the connection
/// otherwise. Ends, closing the port, when the container stops running.
fn listen(
    daemon: &Daemon,
    id: &str,
    listener: &TcpListener,
    behaviour: &Behaviour,
    started: Instant,
) {
    let ready_after = Duration::from_millis(behaviour.ready_after_ms);
    let _ = listener.set_nonblocking(true);
    while daemon.read(|state| {
        state
            .by_id(id)
            .is_some_and(|c| c.state == RunState::Running)
    }) {
        match listener.accept() {
            Ok((stream, _)) => {
                daemon.change(|state| state.by_id_mut(id).map(|c| c.requests += 1));
                if behaviour.mode == "serve" && started.elapsed() >= ready_after {
                    thread::spawn(move || answer_http(&stream));
                }
            }
            Err(_) => thread::sleep(ACCEPT_POLL),
        }
    }
}

/// Reads an HTTP request's head and answers `200 OK`.
fn answer_http(stream: &TcpStream) {
    // An accepted connection takes the listener's mode on Windows.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(READ_LIMIT));
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(n) if n > 0 && !line.trim_end().is_empty() => {}
            _ => break,
        }
    }
    let mut stream = stream;
    let _ = stream.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
    );
}

/// `port <id> <p>/tcp`: after `port_ms`, the host port in the form
/// `port` names, or none; `hang` answers nothing until the client goes; `after_stop_ms` answers that the container does not exist
/// `port_ms` after it has stopped, as once `--rm` has removed it.
fn port(call: &mut Call, args: &[&str]) -> Answered {
    let parsed = parse(args, &[], false)?;
    let [reference, spec] = parsed.rest[..] else {
        return Err(refuse(125, "Error: port needs a container and a port"));
    };
    let prefix = match call.settings.port.as_str() {
        "docker" => Some(""),
        "podman" => Some(" "),
        "none" => None,
        "hang" => {
            call.reply.hang();
            return Ok(0);
        }
        "after_stop_ms" => return port_after_stop(call, reference),
        other => return Err(unknown_mode("port", other)),
    };
    thread::sleep(Duration::from_millis(call.settings.port_ms));
    let wanted = spec.strip_suffix("/tcp").unwrap_or(spec);
    let host_port = call.daemon.read(|state| {
        state.find(reference).map(|c| {
            let published = c.published.is_some_and(|port| port.to_string() == wanted);
            c.host_port
                .filter(|_| published && c.state == RunState::Running)
        })
    });
    let Some(host_port) = host_port else {
        return Err(no_such_container(call.engine, reference));
    };
    match (prefix, host_port) {
        (Some(prefix), Some(host_port)) => {
            call.reply.out(&format!("{prefix}127.0.0.1:{host_port}"));
            Ok(0)
        }
        _ => Err(refuse(
            1,
            format!("Error: No public port '{wanted}/tcp' published for {reference}"),
        )),
    }
}

/// `port`'s `after_stop_ms` mode: waits while the container `reference`
/// names runs, then `port_ms` more, and answers that it does not exist;
/// nothing once the client has gone.
fn port_after_stop(call: &mut Call, reference: &str) -> Answered {
    let running = |state: &State| {
        state
            .find(reference)
            .is_some_and(|c| c.state == RunState::Running)
    };
    while call.daemon.read(running) {
        if call.reply.gone() {
            return Ok(0);
        }
        call.daemon.pause();
    }
    let delay = Duration::from_millis(call.settings.port_ms);
    if !call.reply.pause_while_there(delay) {
        return Ok(0);
    }
    Err(no_such_container(call.engine, reference))
}

/// `logs --tail <n> <id>` and `logs -f <id>`: the lines on
/// their own pipes; a follow goes on with new lines until the container
/// ends or the client goes. With `logs_tail` `dead`, a `logs` that does not
/// follow fails, whether or not the container is there, with Docker's
/// daemon's answer while the removal `--rm` started runs, which is not a
/// not-found text (`daemon/logs.go`).
fn logs(call: &mut Call, args: &[&str]) -> Answered {
    let parsed = parse(args, LOGS_FLAGS, false)?;
    let reference = parsed.one("logs")?;
    if !parsed.has("--follow") {
        match call.settings.logs_tail.as_str() {
            "ok" => {}
            "dead" => {
                return Err(refuse(
                    call.engine.error_code(),
                    "Error response from daemon: can not get logs from container which is dead \
                     or marked for removal",
                ));
            }
            other => return Err(unknown_mode("logs_tail", other)),
        }
    }
    let id = id_of(call, reference)?;
    let tail = match parsed.value("--tail") {
        None | Some("all") => None,
        Some(count) => Some(
            count
                .parse::<usize>()
                .map_err(|_| refuse(125, format!("Error: invalid --tail {count}")))?,
        ),
    };
    let logged = call
        .daemon
        .read(|state| state.by_id(&id).map_or(0, |c| c.logs.len()));
    let from = tail.map_or(0, |count| logged.saturating_sub(count));
    if parsed.has("--follow") {
        follow(call, &id, from);
    } else {
        let lines = call.daemon.read(|state| {
            state
                .by_id(&id)
                .and_then(|c| c.logs.get(from..))
                .unwrap_or_default()
                .to_vec()
        });
        for line in &lines {
            call.reply.line(line);
        }
    }
    Ok(0)
}

/// Prints the container's lines from `from` on, and each new one, until the
/// container stops running, is removed, or the client goes. A follow that
/// has seen the end of a container with `last_chunk_ms` then waits that
/// long and prints `last chunk`. The first follow to end logs the
/// container's `after_follow` lines.
fn follow(call: &mut Call, id: &str, mut from: usize) {
    let last_chunk = call
        .daemon
        .read(|state| state.by_id(id).and_then(|c| c.last_chunk));
    let seen_end = loop {
        let (lines, ended) = call.daemon.read(|state| match state.by_id(id) {
            Some(c) => (
                c.logs.get(from..).unwrap_or_default().to_vec(),
                c.state != RunState::Running,
            ),
            None => (Vec::new(), true),
        });
        from += lines.len();
        for line in &lines {
            call.reply.line(line);
        }
        if ended {
            break true;
        }
        if call.reply.gone() {
            break false;
        }
        call.daemon.pause();
    };
    if seen_end
        && let Some(pause) = last_chunk
        && call.reply.pause_while_there(pause)
    {
        call.reply.out(LAST_CHUNK);
    }
    call.daemon
        .change(|state| state.by_id_mut(id).map(Container::follow_ended));
}

/// `wait <id>`, which looks at the container only `wait_delay_ms`
/// after it starts, as a `wait` that starts that late: with `wait` `ok`, its
/// code once the container has ended, also when it is removed meanwhile;
/// `fail` fails then. A container already removed, as `--rm` removes it, is
/// not found by Docker, and gives Podman the code it kept.
fn wait(call: &mut Call, args: &[&str]) -> Answered {
    let parsed = parse(args, &[], false)?;
    let reference = parsed.one("wait")?;
    let fails = match call.settings.wait.as_str() {
        "ok" => false,
        "fail" => true,
        other => return Err(unknown_mode("wait", other)),
    };
    let delay = Duration::from_millis(call.settings.wait_delay_ms);
    if !call.reply.pause_while_there(delay) {
        return Ok(0);
    }
    if fails {
        return Err(refuse(1, "Error: fake wait failed"));
    }
    let id = match id_of(call, reference) {
        Ok(id) => id,
        Err(not_found) => {
            let kept = (call.engine == Engine::Podman)
                .then(|| call.daemon.read(|state| state.removed_code(reference)))
                .flatten();
            let code = kept.ok_or(not_found)?;
            call.reply.out(&code.to_string());
            return Ok(0);
        }
    };
    loop {
        let end = call.daemon.read(|state| match state.by_id(&id) {
            Some(c) => c.ended().then_some(c.code),
            None => Some(state.removed.get(&id).copied().flatten()),
        });
        match end {
            Some(Some(code)) => {
                call.reply.out(&code.to_string());
                return Ok(0);
            }
            Some(None) => return Err(no_such_container(call.engine, reference)),
            None if call.reply.gone() => return Ok(0),
            None => call.daemon.pause(),
        }
    }
}

/// `inspect --format {{.State.Status}} <id>`: the state with
/// `inspect_status` `real`, a failure with `fail`, any other text as it is.
fn inspect(call: &mut Call, args: &[&str]) -> Answered {
    let parsed = parse(args, &[FORMAT], false)?;
    let reference = parsed.one("inspect")?;
    match parsed.value("--format") {
        Some(STATUS_TEMPLATE) => {}
        other => return Err(unanswered_template(other)),
    }
    match call.settings.inspect_status.as_str() {
        "fail" => Err(refuse(1, "Error: fake inspect failed")),
        "real" => {
            let state = call
                .daemon
                .read(|state| state.find(reference).map(|c| c.state));
            let state = state.ok_or_else(|| {
                refuse(
                    call.engine.error_code(),
                    format!("Error: No such object: {reference}"),
                )
            })?;
            call.reply.out(state.as_str());
            Ok(0)
        }
        text => {
            call.reply.out(text);
            Ok(0)
        }
    }
}

/// `stop -t <n> <id>`: with `stop` `ok`, after `stop_ms` the
/// container ends with 137, and goes if it runs with `--rm`. A container
/// that is not there is not found after `stop_ms` too, as from a slow
/// engine: with `--rm`, a crash report's `stop` finds its container gone.
fn stop(call: &mut Call, args: &[&str]) -> Answered {
    let parsed = parse(args, STOP_FLAGS, false)?;
    let reference = parsed.one("stop")?;
    if let Some(time) = parsed.value("--time")
        && time.parse::<u64>().is_err()
    {
        return Err(refuse(125, format!("Error: invalid --time {time}")));
    }
    match call.settings.stop.as_str() {
        "ok" => {}
        "fail" => return Err(refuse(1, "Error: fake stop failed")),
        other => return Err(unknown_mode("stop", other)),
    }
    thread::sleep(Duration::from_millis(call.settings.stop_ms));
    let found = call.daemon.change(|state| state.end(reference, KILLED));
    if found.is_none() {
        return Err(no_such_container(call.engine, reference));
    }
    call.reply.out(reference);
    Ok(0)
}

/// `rm -f <id or name>`: with `rm` `ok`, the container goes
/// after `rm_ms`, ending with 137 if it ran. With `-f`, a container that is
/// not there is no error, as Docker's client has it. With `not-found` and
/// `in-progress` the container goes too, as the removal `--rm` started
/// would take it, and `rm` fails as an engine that found it gone:
/// `not-found` with the not-found text, as Podman before 5 fails under
/// `-f`; `in-progress` with Docker's daemon's answer while that removal
/// runs.
fn rm(call: &mut Call, args: &[&str]) -> Answered {
    let parsed = parse(args, RM_FLAGS, false)?;
    let reference = parsed.one("rm")?;
    let gone = match call.settings.rm.as_str() {
        "ok" => None,
        "fail" => return Err(refuse(1, "Error: fake rm failed")),
        "not-found" => Some(no_such_container(call.engine, reference)),
        "in-progress" => Some(refuse(
            call.engine.error_code(),
            format!(
                "Error response from daemon: removal of container {reference} is already in \
                 progress"
            ),
        )),
        other => return Err(unknown_mode("rm", other)),
    };
    thread::sleep(Duration::from_millis(call.settings.rm_ms));
    if let Some(refusal) = gone {
        call.daemon.change(|state| state.remove(reference, true));
        return Err(refusal);
    }
    let force = parsed.has("--force");
    match call.daemon.change(|state| state.remove(reference, force)) {
        Removal::Removed => {
            call.reply.out(reference);
            Ok(0)
        }
        Removal::Missing if force => Ok(0),
        Removal::Missing => Err(no_such_container(call.engine, reference)),
        Removal::Running => Err(refuse(
            call.engine.error_code(),
            format!("Error: cannot remove the running container {reference} without -f"),
        )),
    }
}

/// `kill <id>`: a running container ends with 137, and goes if it runs
/// with `--rm`.
fn kill(call: &mut Call, args: &[&str]) -> Answered {
    let parsed = parse(args, &[], false)?;
    let reference = parsed.one("kill")?;
    match call.daemon.change(|state| state.end(reference, KILLED)) {
        Some(true) => {
            call.reply.out(reference);
            Ok(0)
        }
        Some(false) => Err(refuse(
            call.engine.error_code(),
            format!("Error: cannot kill container {reference}: it is not running"),
        )),
        None => Err(no_such_container(call.engine, reference)),
    }
}

/// `ps -a -q --filter label=<k>=<v> --filter status=<s>...`: the
/// first 12 characters of each matching ID, newest first; with `--format
/// {{.State}}`, each one's state instead. Filters on different keys must
/// all match; on `status`, any one.
fn ps(call: &mut Call, args: &[&str]) -> Answered {
    let parsed = parse(args, PS_FLAGS, false)?;
    parsed.none("ps")?;
    let engine = call.engine;
    let mut labels = Vec::new();
    let mut states = Vec::new();
    for filter in parsed.values("--filter") {
        match filter.split_once('=') {
            Some(("label", label)) => labels.push(label),
            Some(("status", state)) if engine.knows_state(state) => states.push(state),
            Some(("status", state)) => {
                return Err(refuse(
                    engine.error_code(),
                    format!("Error: unknown container state: {state}"),
                ));
            }
            _ => {
                return Err(refuse(
                    engine.error_code(),
                    format!("Error: invalid filter {filter}"),
                ));
            }
        }
    }
    let with_state = match parsed.value("--format") {
        None if parsed.has("--quiet") => false,
        Some(STATE_TEMPLATE) => true,
        other => return Err(unanswered_template(other)),
    };
    let all = parsed.has("--all");
    let rows: Vec<String> = call.daemon.read(|state| {
        state
            .containers
            .iter()
            .rev()
            .filter(|c| all || c.state == RunState::Running)
            .filter(|c| labels.iter().all(|label| c.has_label(label)))
            .filter(|c| states.is_empty() || states.contains(&c.state.as_str()))
            .map(|c| {
                if with_state {
                    c.state_text(engine)
                } else {
                    c.id.chars().take(SHORT_ID).collect()
                }
            })
            .collect()
    });
    for row in &rows {
        call.reply.out(row);
    }
    Ok(0)
}

/// `stats --no-stream --format <t> <id>`: the same line for any template.
fn stats(call: &mut Call, args: &[&str]) -> Answered {
    let parsed = parse(args, STATS_FLAGS, false)?;
    let reference = parsed.one("stats")?;
    if !parsed.has("--no-stream") {
        return Err(refuse(
            125,
            "Error: the fake gives stats only with --no-stream",
        ));
    }
    id_of(call, reference)?;
    call.reply.out(STATS);
    Ok(0)
}

// --- Helpers ---

/// The ID of the container `reference` names.
fn id_of(call: &Call, reference: &str) -> Result<String, Refusal> {
    call.daemon
        .read(|state| state.find(reference).map(|c| c.id.clone()))
        .ok_or_else(|| no_such_container(call.engine, reference))
}

fn no_such_container(engine: Engine, reference: &str) -> Refusal {
    refuse(
        engine.error_code(),
        format!("Error: No such container: {reference}"),
    )
}

/// A setting whose mode the fake does not have, which is a mistake in the
/// test.
fn unknown_mode(setting: &str, mode: &str) -> Refusal {
    refuse(2, format!("fake docker: unknown {setting} mode {mode}"))
}

/// A `--format` the fake does not answer, or a missing one: the wrapper
/// passes no other.
fn unanswered_template(template: Option<&str>) -> Refusal {
    refuse(
        125,
        format!("Error: the fake cannot answer the template {template:?}"),
    )
}

/// The labels of `--label <k>=<v>` arguments as an object, or `null` with
/// none.
fn label_object(labels: &[&str]) -> Value {
    if labels.is_empty() {
        return Value::Null;
    }
    let object: Map<String, Value> = labels
        .iter()
        .map(|label| {
            let (key, value) = label.split_once('=').unwrap_or((label, ""));
            (key.to_owned(), Value::from(value))
        })
        .collect();
    Value::Object(object)
}

/// An image name with `:latest` when it names no tag or digest.
fn full_image_name(name: &str) -> String {
    let last = name.rsplit('/').next().unwrap_or(name);
    if last.contains([':', '@']) {
        name.to_owned()
    } else {
        format!("{name}:latest")
    }
}

/// A container ID: 64 lowercase hex characters.
fn random_id() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    (0_u32..4)
        .map(|part| {
            let mut hasher = RandomState::new().build_hasher();
            hasher.write_u64(count);
            hasher.write_u32(part);
            hasher.write_u32(process::id());
            format!("{:016x}", hasher.finish())
        })
        .collect()
}

/// The name of a container made without `--name`.
fn default_name(id: &str) -> String {
    format!("fake-{}", &id[..SHORT_ID.min(id.len())])
}

/// Writes `text` to `path` through a `.part` file and a rename, so a reader
/// never sees half of it. On Windows a rename can meet a reader that holds
/// the file, so it is tried again for up to a second.
fn write_atomically(path: &Path, text: &str) -> io::Result<()> {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    fs::write(&part, text)?;
    let mut tries = 0;
    loop {
        match fs::rename(&part, path) {
            Ok(()) => return Ok(()),
            Err(err) if tries >= FILE_TRIES => return Err(err),
            Err(_) => {
                tries += 1;
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// A file next to this program.
fn sibling(name: &str) -> PathBuf {
    env::current_exe()
        .expect("the fake's own path")
        .with_file_name(name)
}

/// Appends `text` to `path` in one write, so lines from several processes
/// do not mix.
fn append(path: &Path, text: &str) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(text.as_bytes());
    }
}

/// Writes a line to stderr, ignoring a closed pipe.
fn say(line: &str) {
    let _ = io::stderr().write_all(format!("{line}\n").as_bytes());
}
