//! The container backend's pure parts: the time limits of engine commands, the engine's names and texts, the checks of the container settings
//! and their volumes, the image name, the Dockerfile label,
//! the platform, the container's name, the engine argument lists
//! and the readers of their output, the app's
//! fingerprint, and the restart budget, status throttle and log texts. Nothing here runs an engine command.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::download::{hex, random_hex16};
use crate::py_launch;
use crate::r_launch::{self, Os};
use crate::readiness::format_seconds;

// --- Time limits and counts ---

/// `<engine> --version`, run only when no engine is set.
pub const VERSION_LIMIT: Duration = Duration::from_secs(10);
/// `podman machine inspect --format {{.ConnectionInfo.PodmanSocket.Path}}`.
pub const MACHINE_INSPECT_LIMIT: Duration = Duration::from_secs(5);
/// `podman info`.
pub const PODMAN_INFO_LIMIT: Duration = Duration::from_secs(8);
/// `docker context inspect --format {{.Endpoints.docker.Host}}`.
pub const CONTEXT_INSPECT_LIMIT: Duration = Duration::from_secs(5);
/// Each `docker -H <pipe> info` on Windows.
pub const PIPE_INFO_LIMIT: Duration = Duration::from_secs(5);
/// The reachability probe.
pub const PROBE_LIMIT: Duration = Duration::from_secs(8);
/// The leftover listings, and each `rm -f` of the sweep.
pub const LEFTOVER_LIMIT: Duration = Duration::from_secs(10);
/// `<engine> buildx version`.
pub const BUILDX_LIMIT: Duration = Duration::from_secs(10);
/// `<engine> image inspect`.
pub const IMAGE_INSPECT_LIMIT: Duration = Duration::from_secs(10);
/// `<engine> pull`.
pub const PULL_LIMIT: Duration = Duration::from_secs(600);
/// The `ps` listing before old app copies are deleted.
pub const PS_LIMIT: Duration = Duration::from_secs(10);
/// `<engine> run`; a stop does not cancel it.
pub const RUN_LIMIT: Duration = Duration::from_secs(120);
/// `<engine> port`: upstream's `portTimeoutMs`.
pub const PORT_LIMIT: Duration = Duration::from_secs(30);
/// `<engine> logs --tail 5000 <id>`.
pub const LOGS_TAIL_LIMIT: Duration = Duration::from_secs(10);
/// `<engine> inspect --format {{.State.Status}}`.
pub const INSPECT_LIMIT: Duration = Duration::from_secs(10);
/// Each `stop -t 3` and `rm -f` on a failure path, for a superseded start,
/// or by name, and each `rm -f` of the instance sweep.
pub const REMOVE_LIMIT: Duration = Duration::from_secs(15);
/// The stop's deadline is the start of the stop plus `shutdown_timeout`
/// minus this.
pub const STOP_MARGIN: Duration = Duration::from_millis(500);
/// The copy lock's retry.
pub const LOCK_RETRY: Duration = Duration::from_millis(100);
/// How long after `wait` ends it starts again while `inspect` says
/// `running`.
pub const WAIT_RESTART_DELAY: Duration = Duration::from_secs(1);
/// At most this many `wait` restarts within [`WAIT_RESTART_WINDOW`].
pub const WAIT_RESTARTS: usize = 5;
/// The window [`WAIT_RESTARTS`] counts in.
pub const WAIT_RESTART_WINDOW: Duration = Duration::from_secs(60);
/// At most one build or log status per this long.
pub const STATUS_WINDOW: Duration = Duration::from_millis(250);
/// The readiness poll's interval.
pub const READY_INTERVAL: Duration = Duration::from_millis(1000);
/// How long a report of a container's end waits for its followed log to
/// end: upstream's `logEndWaitMs`
/// (`a947dca:inst/electron/backends/container.js:157-159`).
pub const LOG_END_WAIT: Duration = Duration::from_secs(1);
/// The lines `logs --tail` asks for.
pub const LOG_TAIL_LINES: usize = 5000;
/// The seconds `stop -t` gives the container.
pub const STOP_SECONDS: u64 = 3;
/// A status holds a build or log line's first this many characters.
pub const BUILD_LINE_CHARS: usize = 100;

// --- Labels ---

/// `run` labels each container `io.shinytauri.app=<slug>`.
pub const APP_LABEL: &str = "io.shinytauri.app";
/// `run` labels each container `io.shinytauri.instance=<key>` with the
/// run's single-instance key.
pub const INSTANCE_LABEL: &str = "io.shinytauri.instance";
/// A build labels the app's own image with the Dockerfile's hash.
pub const DOCKERFILE_LABEL: &str = "io.shinytauri.dockerfile";

/// The hex characters of the Dockerfile's hash that make the label.
const LABEL_HEX_CHARS: usize = 12;

// --- The engine ---

/// The engines the wrapper drives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EngineKind {
    Docker,
    Podman,
}

impl EngineKind {
    /// The setting's value and the program's name: `docker` or `podman`.
    pub fn name(self) -> &'static str {
        match self {
            EngineKind::Docker => "docker",
            EngineKind::Podman => "podman",
        }
    }

    /// The name in messages: `Docker` or `Podman`.
    pub fn title(self) -> &'static str {
        match self {
            EngineKind::Docker => "Docker",
            EngineKind::Podman => "Podman",
        }
    }

    /// The variable that gives engine commands their host.
    pub fn host_var(self) -> &'static str {
        match self {
            EngineKind::Docker => "DOCKER_HOST",
            EngineKind::Podman => "CONTAINER_HOST",
        }
    }

    /// The error when this engine is set and its program is missing.
    pub fn not_found(self) -> &'static str {
        match self {
            EngineKind::Docker => {
                "Docker was not found.\n\nInstall Docker: https://docs.docker.com/get-docker/"
            }
            EngineKind::Podman => {
                "Podman was not found.\n\n\
                 Install Podman: https://podman.io/getting-started/installation"
            }
        }
    }

    /// The error when the engine has no host or does not answer.
    pub fn cannot_connect(self) -> &'static str {
        match self {
            EngineKind::Docker => {
                "Cannot connect to Docker.\n\n\
                 Ensure Docker Desktop is running, or check your Docker installation.\n\
                 On macOS: Open Docker Desktop from Applications.\n\
                 On Windows: Start Docker Desktop from the Start Menu.\n\
                 On Linux: Run \"sudo systemctl start docker\""
            }
            EngineKind::Podman => {
                "Cannot connect to Podman.\n\n\
                 Start the Podman machine with: podman machine start\n\
                 (On native Linux, ensure the Podman service is available.)"
            }
        }
    }
}

/// The error when no engine is set and neither program is found.
pub const NEITHER_FOUND: &str = "Neither Docker nor Podman was found.\n\n\
     Install Docker: https://docs.docker.com/get-docker/\n\
     Install Podman: https://podman.io/getting-started/installation";

/// The `container_engine` setting: unset, `docker` or `podman`.
pub fn check_engine(value: Option<&str>) -> Result<Option<EngineKind>, String> {
    match value {
        None => Ok(None),
        Some("docker") => Ok(Some(EngineKind::Docker)),
        Some("podman") => Ok(Some(EngineKind::Podman)),
        Some(other) => Err(format!(
            "Unknown container engine {other}: use docker or podman."
        )),
    }
}

// --- Image names ---

/// The most characters an image's name may have before its tag.
const IMAGE_NAME_MAX: usize = 255;

/// The app's own images are `shinytauri/<slug>:<tag>`.
const OWN_IMAGE_PREFIX: &str = "shinytauri/";

/// The longest slug that keeps `shinytauri/<slug>` within
/// [`IMAGE_NAME_MAX`]: 244 characters.
const SLUG_MAX: usize = IMAGE_NAME_MAX - OWN_IMAGE_PREFIX.len();

/// The most characters a tag may have.
const TAG_MAX: usize = 128;

/// `container_image` against distribution/reference's grammar: an
/// optional domain (`host[:port]/`), lowercase path components joined by
/// `/`, an optional `:tag`, an optional `@sha256:<64 hex>`, and at most 255
/// characters before the tag.
pub fn check_image(image: &str) -> Result<(), String> {
    if is_image_reference(image) {
        Ok(())
    } else {
        Err(format!("Invalid container image {image}."))
    }
}

/// `container_tag`: `[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}`.
pub fn check_tag(tag: &str) -> Result<(), String> {
    if is_tag(tag) {
        Ok(())
    } else {
        Err(format!("Invalid container tag {tag}."))
    }
}

/// The slug that names the app's own image:
/// `^[a-z0-9]([a-z0-9-]*[a-z0-9])?$`, at most 244 characters.
pub fn check_slug(slug: &str) -> Result<(), String> {
    let bytes = slug.as_bytes();
    let fits = match (bytes.first(), bytes.last()) {
        (Some(&first), Some(&last)) => {
            bytes.len() <= SLUG_MAX
                && is_lower_alnum(first)
                && is_lower_alnum(last)
                && bytes.iter().all(|&b| is_lower_alnum(b) || b == b'-')
        }
        _ => false,
    };
    if fits {
        Ok(())
    } else {
        Err(format!("App slug {slug} cannot name a container image."))
    }
}

/// The image `run` uses. A configured image is checked and used as
/// given when it holds `@` or a `:` after its last `/`, and otherwise gets
/// `:<tag, or latest>`. Without one, the app's own image is
/// `shinytauri/<slug>:<tag, or latest>`; an unset or empty slug names it by
/// the app type, and a slug that fails [`check_slug`] stops the start. The
/// tag, when set, is checked either way.
pub fn image_name(
    image: Option<&str>,
    tag: Option<&str>,
    slug: Option<&str>,
    app_type: &str,
) -> Result<String, String> {
    if let Some(image) = image {
        check_image(image)?;
    }
    if let Some(tag) = tag {
        check_tag(tag)?;
    }
    let tag = tag.unwrap_or("latest");
    if let Some(image) = image {
        let tagged = image.contains('@') || split_tag(image).1.is_some();
        return Ok(if tagged {
            image.to_owned()
        } else {
            format!("{image}:{tag}")
        });
    }
    let name = match slug.filter(|slug| !slug.is_empty()) {
        Some(slug) => {
            check_slug(slug)?;
            slug
        }
        None => match app_type {
            "r-shiny" | "" => "r-shiny",
            "py-shiny" => "py-shiny",
            _ => "r-py-shiny",
        },
    };
    Ok(format!("{OWN_IMAGE_PREFIX}{name}:{tag}"))
}

/// `name(:tag)?(@sha256:<64 hex>)?`, the name at most
/// [`IMAGE_NAME_MAX`] characters.
fn is_image_reference(image: &str) -> bool {
    let (rest, digest) = match image.split_once('@') {
        Some((rest, digest)) => (rest, Some(digest)),
        None => (image, None),
    };
    let (name, tag) = split_tag(rest);
    name.len() <= IMAGE_NAME_MAX
        && is_image_name(name)
        && tag.is_none_or(is_tag)
        && digest.is_none_or(is_sha256_digest)
}

/// `reference` as its name and the tag after the last `:` that follows its
/// last `/`. A name holds a `:` only in its domain's port, before the first
/// `/`, so that `:` starts the tag.
fn split_tag(reference: &str) -> (&str, Option<&str>) {
    let last_part = reference.rfind('/').map_or(0, |slash| slash + 1);
    match reference[last_part..].rfind(':') {
        Some(colon) => {
            let colon = last_part + colon;
            (&reference[..colon], Some(&reference[colon + 1..]))
        }
        None => (reference, None),
    }
}

/// `(host[:port]/)?component(/component)*`. Neither a domain nor a
/// component holds a `/`, so a domain can only be the part before the first
/// `/`.
fn is_image_name(name: &str) -> bool {
    let is_path = |path: &str| path.split('/').all(is_path_component);
    is_path(name)
        || name
            .split_once('/')
            .is_some_and(|(domain, path)| is_domain(domain) && is_path(path))
}

/// A path component: `[a-z0-9]+(?:(?:[._]|__|[-]+)[a-z0-9]+)*`.
fn is_path_component(component: &str) -> bool {
    let bytes = component.as_bytes();
    let mut at = 0;
    loop {
        let run_start = at;
        while bytes.get(at).copied().is_some_and(is_lower_alnum) {
            at += 1;
        }
        if at == run_start {
            return false;
        }
        match bytes.get(at) {
            None => return true,
            Some(b'.') => at += 1,
            Some(b'_') => {
                at += 1;
                if bytes.get(at) == Some(&b'_') {
                    at += 1;
                }
            }
            Some(b'-') => {
                while bytes.get(at) == Some(&b'-') {
                    at += 1;
                }
            }
            Some(_) => return false,
        }
    }
}

/// A domain with an optional port: `label(\.label)*(:[0-9]+)?`, each label
/// `[A-Za-z0-9]` or `[A-Za-z0-9][A-Za-z0-9-]*[A-Za-z0-9]`.
fn is_domain(domain: &str) -> bool {
    let (host, port) = match domain.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (domain, None),
    };
    host.split('.').all(is_domain_label)
        && port.is_none_or(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
}

/// `[A-Za-z0-9]` or `[A-Za-z0-9][A-Za-z0-9-]*[A-Za-z0-9]`.
fn is_domain_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    match (bytes.first(), bytes.last()) {
        (Some(first), Some(last)) => {
            first.is_ascii_alphanumeric()
                && last.is_ascii_alphanumeric()
                && bytes
                    .iter()
                    .all(|&b| b.is_ascii_alphanumeric() || b == b'-')
        }
        _ => false,
    }
}

/// `[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}`.
fn is_tag(tag: &str) -> bool {
    let bytes = tag.as_bytes();
    match bytes.split_first() {
        Some((&first, rest)) => {
            bytes.len() <= TAG_MAX
                && is_word(first)
                && rest.iter().all(|&b| is_word(b) || b == b'.' || b == b'-')
        }
        None => false,
    }
}

/// `sha256:[0-9a-f]{64}`, the digest after an image's `@`.
fn is_sha256_digest(digest: &str) -> bool {
    digest
        .strip_prefix("sha256:")
        .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(is_lower_hex))
}

/// `[0-9a-f]`.
fn is_lower_hex(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'a'..=b'f')
}

/// `[a-z0-9]`.
fn is_lower_alnum(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit()
}

/// `[A-Za-z0-9_]`.
fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

// --- Environment variables ---

/// The variables the entrypoint reads, which the wrapper sets itself.
const RESERVED_ENV: [&str; 2] = ["PORT", "HOST"];

/// `container_env` as the `-e` pairs of `run`, in file order.
/// Every name is checked first, in order, then each value becomes text: a
/// text as written, a number as serde_json prints it, `true` or `false`.
pub fn env_args(env: &[(String, Value)]) -> Result<Vec<(String, String)>, String> {
    for (name, _) in env {
        check_env_name(name)?;
    }
    env.iter()
        .map(|(name, value)| Ok((name.clone(), env_value(name, value)?)))
        .collect()
}

/// An env name: `^[A-Za-z_][A-Za-z0-9_]*$`, and not `PORT` or `HOST`.
fn check_env_name(name: &str) -> Result<(), String> {
    let bytes = name.as_bytes();
    let fits = match bytes.split_first() {
        Some((&first, rest)) => {
            (first.is_ascii_alphabetic() || first == b'_') && rest.iter().all(|&b| is_word(b))
        }
        None => false,
    };
    if !fits {
        return Err(format!("Invalid container env name {name}."));
    }
    if RESERVED_ENV.contains(&name) {
        return Err(format!(
            "Container env {name} is set by shinytauri and cannot be changed."
        ));
    }
    Ok(())
}

/// An env value as text; `null`, an array or an object is refused.
fn env_value(name: &str, value: &Value) -> Result<String, String> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Number(number) => Ok(number.to_string()),
        Value::Bool(flag) => Ok(flag.to_string()),
        Value::Null | Value::Array(_) | Value::Object(_) => Err(format!(
            "Container env {name} must be text, a number or true/false."
        )),
    }
}

// --- Volumes ---

/// Why a host side is refused.
const CLIMBS_OUT: &str = "it climbs out of its folder with `..`";
const HOLDS_SEPARATOR: &str = "it holds a `:` or `,`";
const NOT_FULL_PATH: &str = "it is not a full path";
const DISK_ROOT: &str = "it is the root of a disk";
const HOME_OR_ABOVE: &str = "it is your home folder or a folder above it";
const SHINYTAURI_FILES: &str = "it holds shinytauri's runtimes and libraries";
const SYSTEM_FOLDER: &str = "it is a system folder";
const ENGINE_ACCESS: &str = "it gives access to the container engine";

/// The system folders of macOS and Linux.
const UNIX_SYSTEM: [&str; 14] = [
    "/bin", "/boot", "/dev", "/etc", "/lib", "/lib32", "/lib64", "/proc", "/root", "/run", "/sbin",
    "/sys", "/usr", "/var",
];

/// macOS's own system folders. `/private` itself is refused as the
/// folder above two of them.
const MAC_SYSTEM: [&str; 4] = ["/System", "/Library", "/private/etc", "/private/var"];

/// Folders inside a system folder that stay allowed: Fedora's removable
/// disks, the macOS temp folders, and Fedora Atomic's homes and more.
const UNIX_SYSTEM_EXCEPT: [&str; 6] = [
    "/run/media",
    "/var/folders",
    "/var/home",
    "/var/mnt",
    "/var/srv",
    "/var/opt",
];

/// The macOS temp folders as their links resolve.
const MAC_SYSTEM_EXCEPT: &str = "/private/var/folders";

/// The variables that name Windows's system folders.
const WINDOWS_SYSTEM_VARS: [&str; 4] = [
    "SystemRoot",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramData",
];

/// The engine sockets at fixed places.
const FIXED_SOCKETS: [&str; 3] = [
    "/var/run/docker.sock",
    "/run/docker.sock",
    "/run/podman/podman.sock",
];

/// The folder under a home that holds the wrapper's runtimes, libraries and
/// venvs, as `preferences.rs` names it.
const WRAPPER_DIR: &str = ".shinytauri";

/// The places that are refused, as text paths in the form `os` writes
/// them. `system` and `system_except` hold no links; the homes and the
/// sockets are compared as written and, for rules on [`Os::current`], as
/// their links resolve too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VolumeRules {
    /// The system whose paths these are. Windows rules also split on `\`
    /// and ignore letter case.
    pub os: Os,
    /// The home `~` stands for, never moved by `SHINYTAURI_HOME`.
    pub real_home: PathBuf,
    /// The wrapper's home, whose `.shinytauri` is refused as the real
    /// home's is.
    pub wrapper_home: PathBuf,
    /// Refused with everything inside them, and with a folder above them.
    pub system: Vec<String>,
    /// Folders inside a system folder that stay allowed, with everything
    /// inside them.
    pub system_except: Vec<String>,
    /// Refused with every folder above them.
    pub sockets: Vec<String>,
}

impl VolumeRules {
    /// The rules for `os`: the system folders of macOS and Linux, with macOS's
    /// own on [`Os::Mac`], or Windows's from `SystemRoot`, `ProgramFiles`,
    /// `ProgramFiles(x86)` and `ProgramData` (each skipped when unset or
    /// empty); and the sockets: `engine_socket` (the socket file), the fixed
    /// ones, two under `$XDG_RUNTIME_DIR` when that is set, and two under the
    /// real home. `var` reads a variable.
    pub fn for_env(
        os: Os,
        real_home: &Path,
        wrapper_home: &Path,
        engine_socket: Option<&str>,
        var: impl Fn(&str) -> Option<OsString>,
    ) -> VolumeRules {
        let var = |name: &str| {
            var(name)
                .map(|value| value.to_string_lossy().into_owned())
                .filter(|value| !value.is_empty())
        };
        let texts =
            |paths: &[&str]| -> Vec<String> { paths.iter().map(|&path| path.to_owned()).collect() };
        let (system, system_except) = match os {
            Os::Windows => (
                WINDOWS_SYSTEM_VARS.into_iter().filter_map(var).collect(),
                Vec::new(),
            ),
            Os::Mac => {
                let mut system = texts(&UNIX_SYSTEM);
                system.extend(texts(&MAC_SYSTEM));
                let mut except = texts(&UNIX_SYSTEM_EXCEPT);
                except.push(MAC_SYSTEM_EXCEPT.to_owned());
                (system, except)
            }
            Os::Linux => (texts(&UNIX_SYSTEM), texts(&UNIX_SYSTEM_EXCEPT)),
        };

        let mut sockets: Vec<String> = engine_socket.into_iter().map(str::to_owned).collect();
        sockets.extend(texts(&FIXED_SOCKETS));
        if let Some(runtime) = var("XDG_RUNTIME_DIR") {
            sockets.push(format!("{runtime}/docker.sock"));
            sockets.push(format!("{runtime}/podman/podman.sock"));
        }
        let home = path_text(real_home);
        sockets.push(format!("{home}/.docker/run/docker.sock"));
        sockets.push(format!("{home}/.colima/docker.sock"));

        VolumeRules {
            os,
            real_home: real_home.to_path_buf(),
            wrapper_home: wrapper_home.to_path_buf(),
            system,
            system_except,
            sockets,
        }
    }

    /// [`VolumeRules::for_env`] with the process's own variables.
    pub fn system(
        os: Os,
        real_home: &Path,
        wrapper_home: &Path,
        engine_socket: Option<&str>,
    ) -> VolumeRules {
        VolumeRules::for_env(os, real_home, wrapper_home, engine_socket, |name| {
            std::env::var_os(name)
        })
    }

    /// Why the full path `path` is refused, or `None`. Each reason is tried in
    /// order against both forms of the path, and the first that either form
    /// meets is the answer.
    fn refusal(&self, path: &str) -> Option<&'static str> {
        let host = self.forms(path);
        let meets = |places: &[PathKey], test: fn(&PathKey, &PathKey) -> bool| {
            host.iter()
                .any(|form| places.iter().any(|place| test(form, place)))
        };

        if host.iter().any(PathKey::is_disk_root) {
            return Some(DISK_ROOT);
        }
        let homes = self.forms(&path_text(&self.real_home));
        if meets(&homes, PathKey::is_or_above) {
            return Some(HOME_OR_ABOVE);
        }
        let wrapper_dirs: Vec<PathKey> = [&self.real_home, &self.wrapper_home]
            .into_iter()
            .flat_map(|home| self.forms(&format!("{}/{WRAPPER_DIR}", path_text(home))))
            .collect();
        if meets(&wrapper_dirs, PathKey::is_inside) {
            return Some(SHINYTAURI_FILES);
        }
        if host.iter().any(|form| self.is_system(form)) {
            return Some(SYSTEM_FOLDER);
        }
        let sockets: Vec<PathKey> = self
            .sockets
            .iter()
            .flat_map(|socket| self.forms(socket))
            .collect();
        if is_pipe_name(path) || meets(&sockets, PathKey::is_or_above) {
            return Some(ENGINE_ACCESS);
        }
        None
    }

    /// `form` is a system folder: inside a listed one and not inside an
    /// exception, or a folder above a listed one (`/private` on macOS; on
    /// every system a disk's root, which is refused before this).
    fn is_system(&self, form: &PathKey) -> bool {
        let keys = |paths: &[String]| -> Vec<PathKey> {
            paths
                .iter()
                .map(|path| PathKey::new(path, self.os))
                .collect()
        };
        let except = keys(&self.system_except);
        keys(&self.system).iter().any(|folder| {
            (form.is_inside(folder) && !except.iter().any(|allowed| form.is_inside(allowed)))
                || (folder.is_inside(form) && folder != form)
        })
    }

    /// A path's forms: as written and, for rules on [`Os::current`], as its
    /// links resolve, when that differs.
    fn forms(&self, path: &str) -> Vec<PathKey> {
        let mut forms = vec![PathKey::new(path, self.os)];
        if self.os == Os::current()
            && let Some(resolved) = resolve_links(path)
        {
            let key = PathKey::new(&resolved, self.os);
            if !forms.contains(&key) {
                forms.push(key);
            }
        }
        forms
    }
}

/// The `-v` text of one `container_volumes` pair: its checks in order, the
/// first failure giving its text. A named volume passes as written; a path
/// passes as it reads once it is a full path, never resolved.
pub fn volume_arg(host: &str, container: &Value, rules: &VolumeRules) -> Result<String, String> {
    let container = match container {
        Value::String(text) if is_container_path(text) => text,
        Value::String(text) => return Err(format!("Invalid container path {text} for {host}.")),
        other => return Err(format!("Invalid container path {other} for {host}.")),
    };
    let refuse = |reason: &str| {
        Err(format!(
            "Refusing to mount {host} into the container: {reason}."
        ))
    };
    if host.split(['/', '\\']).any(|part| part == "..") {
        return refuse(CLIMBS_OUT);
    }
    if is_named_volume(host) {
        return Ok(format!("{host}:{container}"));
    }
    if holds_separator(host) {
        return refuse(HOLDS_SEPARATOR);
    }
    let path = expand_home(host, &rules.real_home, rules.os);
    if !is_full_path(&path, rules.os) {
        return refuse(NOT_FULL_PATH);
    }
    match rules.refusal(&path) {
        Some(reason) => refuse(reason),
        None => Ok(format!("{path}:{container}")),
    }
}

/// `^/[^:,]*$`, then optionally exactly `:ro` or `:rw`, and not
/// `/` or `/app` as the engine reads the path.
fn is_container_path(container: &str) -> bool {
    let path = container
        .strip_suffix(":ro")
        .or_else(|| container.strip_suffix(":rw"))
        .unwrap_or(container);
    if !path.starts_with('/') || path.contains([':', ',']) {
        return false;
    }
    let key = PathKey::new(path, Os::Linux);
    !(key.parts.is_empty() || key.parts == ["app"])
}

/// Docker's volume-name rule `^[A-Za-z0-9][A-Za-z0-9_.-]+$`.
fn is_named_volume(host: &str) -> bool {
    match host.as_bytes() {
        [first, rest @ ..] if !rest.is_empty() => {
            first.is_ascii_alphanumeric()
                && rest
                    .iter()
                    .all(|&byte| is_word(byte) || byte == b'.' || byte == b'-')
        }
        _ => false,
    }
}

/// A drive prefix: a letter, `:`, then `\` or `/`.
fn has_drive_prefix(path: &str) -> bool {
    matches!(path.as_bytes(), [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic())
}

/// A `,`, or a `:` other than a drive prefix's, on every system.
fn holds_separator(host: &str) -> bool {
    let rest = if has_drive_prefix(host) {
        &host[2..]
    } else {
        host
    };
    rest.contains([':', ','])
}

/// A leading `~` alone or `~/` becomes the real home. Under
/// Windows rules the rest's `/` become `\`, so the path keeps the home's
/// one separator (a Windows file name cannot hold `/`).
fn expand_home(host: &str, real_home: &Path, os: Os) -> String {
    let home = path_text(real_home);
    match host.strip_prefix('~') {
        Some("") => home,
        Some(rest) if rest.starts_with('/') => {
            let home = home.strip_suffix(['/', '\\']).unwrap_or(&home);
            match os {
                Os::Windows => format!("{home}{}", rest.replace('/', "\\")),
                Os::Mac | Os::Linux => format!("{home}{rest}"),
            }
        }
        _ => host.to_owned(),
    }
}

/// A full path is `/...` on macOS and Linux, `X:\...` or `X:/...` on Windows.
fn is_full_path(path: &str, os: Os) -> bool {
    match os {
        Os::Windows => has_drive_prefix(path),
        Os::Mac | Os::Linux => path.starts_with('/'),
    }
}

/// A Windows pipe name, `\\.\pipe\` or `//./pipe/` in any case and with
/// either slash, which reaches the engine as a socket does.
fn is_pipe_name(path: &str) -> bool {
    path.replace('\\', "/")
        .to_lowercase()
        .starts_with("//./pipe/")
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The full path `path` as its links resolve: the deepest part of it that
/// exists, canonicalized, with the rest added as written, so a folder not
/// made yet resolves through the links above it. `None` for a path that
/// is not full on this system, or when no part of it exists. A Windows
/// `\\?\` prefix is dropped.
fn resolve_links(path: &str) -> Option<String> {
    let mut base = Path::new(path);
    if !base.is_absolute() {
        return None;
    }
    let mut rest = Vec::new();
    let mut resolved = loop {
        if let Ok(resolved) = std::fs::canonicalize(base) {
            break resolved;
        }
        rest.push(base.file_name()?);
        base = base.parent()?;
    };
    for part in rest.into_iter().rev() {
        resolved.push(part);
    }
    let resolved = path_text(&resolved);
    Some(match resolved.strip_prefix(r"\\?\") {
        Some(unc) if unc.starts_with(r"UNC\") => format!(r"\\{}", &unc[4..]),
        Some(drive) => drive.to_owned(),
        None => resolved,
    })
}

/// A full path as the volume checks compare it: its root (`/`, or `x:`
/// for a drive under Windows rules) apart from its parts, empty and `.`
/// parts dropped. Windows rules also split on `\` and lowercase.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PathKey {
    root: String,
    parts: Vec<String>,
}

impl PathKey {
    fn new(path: &str, os: Os) -> PathKey {
        let windows = os == Os::Windows;
        let path = if windows {
            path.to_lowercase()
        } else {
            path.to_owned()
        };
        let separator = move |c: char| c == '/' || (windows && c == '\\');
        let (root, rest) = match path.as_bytes() {
            [letter, b':', ..] if windows && letter.is_ascii_alphabetic() => path.split_at(2),
            _ if path.starts_with(separator) => ("/", path.as_str()),
            _ => ("", path.as_str()),
        };
        PathKey {
            root: root.to_owned(),
            parts: rest
                .split(separator)
                .filter(|part| !part.is_empty() && *part != ".")
                .map(str::to_owned)
                .collect(),
        }
    }

    /// `/` or a drive's root.
    fn is_disk_root(&self) -> bool {
        !self.root.is_empty() && self.parts.is_empty()
    }

    /// `self` is `folder` or lies inside it.
    fn is_inside(&self, folder: &PathKey) -> bool {
        self.root == folder.root && self.parts.starts_with(&folder.parts)
    }

    /// `self` is `place` or a folder above it.
    fn is_or_above(&self, place: &PathKey) -> bool {
        place.is_inside(self)
    }
}

// --- The Dockerfile label ---

/// The label of an image built from a Dockerfile of these bytes: the first
/// 12 characters of their SHA-256 in lowercase hex.
pub fn dockerfile_label(bytes: &[u8]) -> String {
    let mut label = hex(&Sha256::digest(bytes));
    label.truncate(LABEL_HEX_CHARS);
    label
}

/// The `io.shinytauri.dockerfile` label in the output of
/// `image inspect --format {{json .Config.Labels}}`: its last
/// non-empty line, read as JSON. `null`, an object without the label, a
/// label that is not text, or a line that is not JSON gives `None`.
pub fn label_from_inspect(stdout: &str) -> Option<String> {
    let labels: Value = serde_json::from_str(last_line(stdout)?).ok()?;
    labels.get(DOCKERFILE_LABEL)?.as_str().map(str::to_owned)
}

// --- Names and the platform ---

/// A fresh container name, `shinytauri-<16 lowercase hex>`.
pub fn container_name() -> String {
    format!("shinytauri-{}", random_hex16())
}

/// The platform `pull` and the build ask for: `linux/arm64` for
/// `aarch64`, `linux/amd64` for any other architecture.
pub fn platform_for(arch: &str) -> &'static str {
    if arch == "aarch64" {
        "linux/arm64"
    } else {
        "linux/amd64"
    }
}

/// [`platform_for`] the architecture the wrapper is built for.
pub fn current_platform() -> &'static str {
    platform_for(std::env::consts::ARCH)
}

// --- Engine argument lists ---
//
// Each list is the arguments after the program. Every element is one argv
// element with no shell between, and a Go template after `--format` is one
// element with no quote characters in it.

/// `words` as an argument list.
fn arg_list<const N: usize>(words: [&str; N]) -> Vec<OsString> {
    words.into_iter().map(OsString::from).collect()
}

/// `label=io.shinytauri.app=<slug>`, the filter for one app's containers.
fn app_filter(slug: &str) -> String {
    format!("label={APP_LABEL}={slug}")
}

/// `--version`, run only when no engine is set.
pub fn version_args() -> Vec<OsString> {
    arg_list(["--version"])
}

/// `machine inspect --format {{.ConnectionInfo.PodmanSocket.Path}}`, the
/// Podman machine's socket.
pub fn machine_inspect_args() -> Vec<OsString> {
    arg_list([
        "machine",
        "inspect",
        "--format",
        "{{.ConnectionInfo.PodmanSocket.Path}}",
    ])
}

/// `info`, Podman's default connection and reachability probe.
pub fn info_args() -> Vec<OsString> {
    arg_list(["info"])
}

/// `context inspect --format {{.Endpoints.docker.Host}}`, Docker's host.
pub fn context_inspect_args() -> Vec<OsString> {
    arg_list([
        "context",
        "inspect",
        "--format",
        "{{.Endpoints.docker.Host}}",
    ])
}

/// `-H <pipe> info`, one of Docker's Windows pipes.
pub fn pipe_info_args(pipe: &str) -> Vec<OsString> {
    arg_list(["-H", pipe, "info"])
}

/// `version --format {{json .Server}}`, Docker's reachability probe.
pub fn server_version_args() -> Vec<OsString> {
    arg_list(["version", "--format", "{{json .Server}}"])
}

/// The listing of the app's containers left behind. Docker:
/// `ps -a -q --filter label=io.shinytauri.app=<s> --filter status=exited
/// --filter status=dead`; Podman the same without `--filter status=dead`,
/// a state it does not know.
pub fn leftover_args(kind: EngineKind, slug: &str) -> Vec<OsString> {
    let mut args = arg_list([
        "ps",
        "-a",
        "-q",
        "--filter",
        &app_filter(slug),
        "--filter",
        "status=exited",
    ]);
    if kind == EngineKind::Docker {
        args.extend(arg_list(["--filter", "status=dead"]));
    }
    args
}

/// The listing of every container of the instance `key`, whatever its
/// state: `ps -a -q --filter label=io.shinytauri.instance=<key>`.
pub fn instance_args(key: &str) -> Vec<OsString> {
    arg_list([
        "ps",
        "-a",
        "-q",
        "--filter",
        &format!("label={INSTANCE_LABEL}={key}"),
    ])
}

/// The listing of the app's containers that are created, running or paused,
/// before old app copies are deleted:
/// `ps -a -q --filter label=io.shinytauri.app=<s> --filter status=created
/// --filter status=running --filter status=paused`.
pub fn running_args(slug: &str) -> Vec<OsString> {
    arg_list([
        "ps",
        "-a",
        "-q",
        "--filter",
        &app_filter(slug),
        "--filter",
        "status=created",
        "--filter",
        "status=running",
        "--filter",
        "status=paused",
    ])
}

/// `buildx version`, which picks the build command.
pub fn buildx_version_args() -> Vec<OsString> {
    arg_list(["buildx", "version"])
}

/// The build of the app's own image from `context`. With
/// `buildx`: `buildx build --platform <P> --load --pull --progress=plain
/// --label io.shinytauri.dockerfile=<label> -t <image> <context>`; without
/// it the same with `build` and no `--load`.
pub fn build_args(
    buildx: bool,
    platform: &str,
    label: &str,
    image: &str,
    context: &Path,
) -> Vec<OsString> {
    let mut args = if buildx {
        arg_list(["buildx", "build", "--platform", platform, "--load"])
    } else {
        arg_list(["build", "--platform", platform])
    };
    args.extend(arg_list([
        "--pull",
        "--progress=plain",
        "--label",
        &format!("{DOCKERFILE_LABEL}={label}"),
        "-t",
        image,
    ]));
    args.push(context.as_os_str().to_owned());
    args
}

/// `image inspect <image>`: is the image there?
pub fn image_inspect_args(image: &str) -> Vec<OsString> {
    arg_list(["image", "inspect", image])
}

/// `image inspect --format {{json .Config.Labels}} <image>`, the image's
/// labels.
pub fn label_inspect_args(image: &str) -> Vec<OsString> {
    arg_list([
        "image",
        "inspect",
        "--format",
        "{{json .Config.Labels}}",
        image,
    ])
}

/// `pull --platform <P> <image>`.
pub fn pull_args(platform: &str, image: &str) -> Vec<OsString> {
    arg_list(["pull", "--platform", platform, image])
}

/// What one `run` starts: the app's slug for the label, the
/// container's name, the port the server listens on inside the container,
/// the app copy mounted at `/app`, the `-v` texts of the volumes and
/// the env pairs in file order, the image, and the run's
/// instance key for its label, when the app has one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunPlan {
    pub slug: String,
    pub name: String,
    pub server_port: u16,
    pub copy: PathBuf,
    pub volumes: Vec<String>,
    pub env: Vec<(String, String)>,
    pub image: String,
    pub instance: Option<String>,
}

/// The argument list:
/// `run -d --rm --pull never --label io.shinytauri.app=<s> [--label io.shinytauri.instance=<key>] --name <name> -p 127.0.0.1::<server_port> -v <copy>:/app[:z] -e PORT=<server_port> -e HOST=0.0.0.0 [-v <volume>]... [-e <KEY>=<value>]... <image>`,
/// with the instance label when the plan has a key, and `:z` for [`Os::Linux`]
/// hosts only. The copy's path goes into its `-v` element as it is, never
/// through text. With `--rm` the engine removes the container once it stops,
/// however it stops.
pub fn run_args(plan: &RunPlan, os: Os) -> Vec<OsString> {
    let port = plan.server_port;
    let mut mount = plan.copy.clone().into_os_string();
    mount.push(match os {
        Os::Linux => ":/app:z",
        Os::Mac | Os::Windows => ":/app",
    });

    let mut args = arg_list([
        "run",
        "-d",
        "--rm",
        "--pull",
        "never",
        "--label",
        &format!("{APP_LABEL}={}", plan.slug),
    ]);
    if let Some(key) = &plan.instance {
        args.extend(arg_list(["--label", &format!("{INSTANCE_LABEL}={key}")]));
    }
    args.extend(arg_list([
        "--name",
        &plan.name,
        "-p",
        &format!("127.0.0.1::{port}"),
        "-v",
    ]));
    args.push(mount);
    args.extend(arg_list([
        "-e",
        &format!("PORT={port}"),
        "-e",
        "HOST=0.0.0.0",
    ]));
    for volume in &plan.volumes {
        args.extend(arg_list(["-v", volume]));
    }
    for (name, value) in &plan.env {
        args.extend(arg_list(["-e", &format!("{name}={value}")]));
    }
    args.push(OsString::from(&plan.image));
    args
}

/// `port <id> <server_port>/tcp`, the host port the engine picked.
pub fn port_args(id: &str, server_port: u16) -> Vec<OsString> {
    arg_list(["port", id, &format!("{server_port}/tcp")])
}

/// `logs -f <id>`, the container's output from its start for as long as it
/// lives.
pub fn logs_follow_args(id: &str) -> Vec<OsString> {
    arg_list(["logs", "-f", id])
}

/// `logs --tail 5000 <id>`, the end of the container's output for the
/// details of an error.
pub fn logs_tail_args(id: &str) -> Vec<OsString> {
    arg_list(["logs", "--tail", &LOG_TAIL_LINES.to_string(), id])
}

/// `wait <id>`, which ends with the container.
pub fn wait_args(id: &str) -> Vec<OsString> {
    arg_list(["wait", id])
}

/// `inspect --format {{.State.Status}} <id>`, asked when `wait` ends
/// without a code.
pub fn inspect_status_args(id: &str) -> Vec<OsString> {
    arg_list(["inspect", "--format", "{{.State.Status}}", id])
}

/// `stop -t 3 <id>`.
pub fn stop_args(id: &str) -> Vec<OsString> {
    arg_list(["stop", "-t", &STOP_SECONDS.to_string(), id])
}

/// `rm -f <id or name>`.
pub fn rm_args(id_or_name: &str) -> Vec<OsString> {
    arg_list(["rm", "-f", id_or_name])
}

/// An argument list as one line of text, its elements joined by spaces and
/// read lossily, for the `Running:` line.
pub fn args_text(args: &[OsString]) -> String {
    args.iter()
        .map(|arg| arg.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ")
}

// --- Reading engine output ---

/// The characters of a container ID the wrapper keeps.
const SHORT_ID_CHARS: usize = 12;

/// The most characters a full container ID has.
const FULL_ID_CHARS: usize = 64;

/// The last non-empty line of `stdout`, trimmed, so that a warning line
/// before it, CRLF ends and blank last lines are passed over.
fn last_line(stdout: &str) -> Option<&str> {
    stdout.lines().map(str::trim).rfind(|line| !line.is_empty())
}

/// The container ID in `run`'s stdout: the first 12 characters of
/// its last non-empty line, which must all be `[0-9a-f]`.
pub fn parse_container_id(stdout: &str) -> Option<String> {
    let id = last_line(stdout)?.get(..SHORT_ID_CHARS)?;
    id.bytes().all(is_lower_hex).then(|| id.to_owned())
}

/// The host port in `port`'s stdout: the output trimmed, then its first line,
/// matched as `:(\d+)\s*$`, which passes over Podman's leading space. 0, which
/// shinyelectron reads as no port, and a number above 65535 give `None`.
pub fn parse_host_port(stdout: &str) -> Option<u16> {
    let line = stdout.trim().split('\n').next()?.trim_end();
    let digits_at = line.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let (before, digits) = line.split_at(digits_at);
    if digits.is_empty() || !before.ends_with(':') {
        return None;
    }
    digits.parse::<u16>().ok().filter(|&port| port != 0)
}

/// The container's exit code in `wait`'s stdout: its last non-empty
/// line as an integer.
pub fn parse_wait_code(stdout: &str) -> Option<i64> {
    last_line(stdout)?.parse().ok()
}

/// The container IDs in `ps -a -q`'s stdout: each trimmed line
/// that is 12 to 64 characters of `[0-9a-f]`. Any other line, a warning or
/// one starting with `-`, is passed over, since each ID becomes an `rm -f`
/// argument.
pub fn parse_ids(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| {
            (SHORT_ID_CHARS..=FULL_ID_CHARS).contains(&line.len()) && line.bytes().all(is_lower_hex)
        })
        .map(str::to_owned)
        .collect()
}

/// What an engine's error output says when an image or container does not
/// exist: Docker's "No such image", "No such container" and "No
/// such object", Podman's "image not known", "no such container" and
/// "container not known".
const NOT_FOUND_WORDS: [&str; 5] = [
    "no such image",
    "no such container",
    "no such object",
    "image not known",
    "container not known",
];

/// What Docker's daemon says to an `rm` while the removal `--rm` started
/// runs.
const REMOVAL_IN_PROGRESS: &str = "already in progress";

/// Whether an engine's error output says that an image or container does
/// not exist, rather than that the engine failed: `text` with its
/// ASCII letters lowercased holds one of [`NOT_FOUND_WORDS`], as upstream's
/// case-insensitive `saysNotFound`
/// (`a947dca:inst/electron/backends/container.js:97-99`).
pub fn says_not_found(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    NOT_FOUND_WORDS.iter().any(|words| text.contains(words))
}

/// Whether a stop's `rm -f` leaves the container gone: it
/// `succeeded`, or its `stderr` [`says_not_found`], or holds "already in
/// progress" in any case. With `--rm` the engine removes the container once
/// `stop` ends it, so `rm -f` follows or races that removal.
pub fn rm_removed(succeeded: bool, stderr: &str) -> bool {
    succeeded || says_not_found(stderr) || stderr.to_ascii_lowercase().contains(REMOVAL_IN_PROGRESS)
}

// --- The app fingerprint ---

/// The hex characters of the fingerprint that name an app copy.
const FINGERPRINT_HEX_CHARS: usize = 16;

/// The fingerprint of the app folder `app`: the first
/// 16 lowercase hex characters of the SHA-256 over one record per entry
/// inside it, walked without following links and sorted by the relative
/// path written with `/`: a file `F\0<path>\0<size>\0<mtime secs>.<mtime
/// nanos>\n`, a folder `D\0<path>\n`, a link `L\0<path>\0<target>\n`. An
/// mtime before 1970 counts as `0.0`. Names and link targets go in as the
/// system holds them, so a name that is not UTF-8 still counts as itself.
///
/// A suite app's `app_id` goes in first, as the record `I\0<id>\n`: a suite's apps share one copies' folder, and two of them whose
/// files have the same names, sizes and mtimes must not share a copy. A
/// single app passes `None`, which keeps its fingerprint as it was.
pub fn app_fingerprint(app: &Path, app_id: Option<&str>) -> io::Result<String> {
    let mut records = BTreeMap::new();
    fingerprint_records(app, &[], &mut records)?;
    let mut hasher = Sha256::new();
    if let Some(id) = app_id {
        hasher.update(format!("I\0{id}\n"));
    }
    for record in records.values() {
        hasher.update(record);
    }
    let mut fingerprint = hex(&hasher.finalize());
    fingerprint.truncate(FINGERPRINT_HEX_CHARS);
    Ok(fingerprint)
}

/// Adds the record of every entry inside `folder`, whose relative path is
/// `prefix` (empty for the app folder itself), to `records`, keyed by its
/// relative path.
fn fingerprint_records(
    folder: &Path,
    prefix: &[u8],
    records: &mut BTreeMap<Vec<u8>, Vec<u8>>,
) -> io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let mut path = prefix.to_vec();
        if !path.is_empty() {
            path.push(b'/');
        }
        path.extend_from_slice(entry.file_name().as_encoded_bytes());

        // A `DirEntry`'s type and metadata are the entry's own, never a
        // link's target's.
        let kind = entry.file_type()?;
        let mut record = Vec::new();
        if kind.is_symlink() {
            let target = std::fs::read_link(entry.path())?;
            record.extend_from_slice(b"L\0");
            record.extend_from_slice(&path);
            record.push(0);
            record.extend_from_slice(target.as_os_str().as_encoded_bytes());
        } else if kind.is_dir() {
            fingerprint_records(&entry.path(), &path, records)?;
            record.extend_from_slice(b"D\0");
            record.extend_from_slice(&path);
        } else {
            let metadata = entry.metadata()?;
            let since_1970 = metadata
                .modified()?
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            record.extend_from_slice(b"F\0");
            record.extend_from_slice(&path);
            record.extend_from_slice(
                format!(
                    "\0{}\0{}.{}",
                    metadata.len(),
                    since_1970.as_secs(),
                    since_1970.subsec_nanos()
                )
                .as_bytes(),
            );
        }
        record.push(b'\n');
        records.insert(path, record);
    }
    Ok(())
}

// --- Restarts and statuses ---

/// Counts `wait` restarts while `inspect` says `running`: it keeps the times of earlier restarts, and allows one while fewer
/// than `limit` fall within the `window` before it.
#[derive(Clone, Debug)]
pub struct RestartBudget {
    limit: usize,
    window: Duration,
    restarts: Vec<Instant>,
}

impl RestartBudget {
    /// A budget of `limit` restarts within `window`, from
    /// `limits.wait_restarts` and `limits.wait_restart_window`.
    pub fn new(limit: usize, window: Duration) -> RestartBudget {
        RestartBudget {
            limit,
            window,
            restarts: Vec::new(),
        }
    }

    /// Whether a restart at `now` is allowed; an allowed one is counted.
    pub fn allow(&mut self, now: Instant) -> bool {
        let window = self.window;
        self.restarts
            .retain(|&restart| now.saturating_duration_since(restart) <= window);
        let allowed = self.restarts.len() < self.limit;
        if allowed {
            self.restarts.push(now);
        }
        allowed
    }
}

/// The status throttle's slot: each message replaces
/// the one still waiting, and a tick takes the newest.
#[derive(Clone, Debug, Default)]
pub struct LatestLine {
    pending: Option<String>,
}

impl LatestLine {
    /// Makes `line` the one waiting, in place of any earlier one.
    pub fn push(&mut self, line: String) {
        self.pending = Some(line);
    }

    /// The line waiting, if any, leaving none.
    pub fn take(&mut self) -> Option<String> {
        self.pending.take()
    }
}

/// What the start screen says for a line of an image's build, or `None` for
/// one that tells a person nothing, such as a layer's checksum. It names the
/// step, as BuildKit (`#7 [2/5] RUN`), Docker's older builder
/// (`Step 2/5 : RUN`) and Podman (`STEP 2/5: RUN`) print it, or the package
/// that R or pip installs in it.
pub fn build_message(line: &str) -> Option<String> {
    let line = line.trim();
    let line = match line.strip_prefix('#').and_then(|rest| rest.split_once(' ')) {
        Some((number, rest)) if is_number(number) => rest,
        _ => line,
    };
    if let Some((step, steps)) = build_step(line) {
        return Some(format!(
            "Building container image, step {step} of {steps}..."
        ));
    }
    // BuildKit puts the step's seconds before what a command prints.
    let printed = match line.split_once(' ') {
        Some((seconds, rest)) if seconds.parse::<f64>().is_ok() => rest,
        _ => line,
    };
    package_message(printed)
}

/// What the start screen says for a line the container's app printed, or
/// `None` for one that tells a person nothing, such as the server's log of
/// its requests. A native app's lines are read the same way.
pub fn app_message(line: &str) -> Option<String> {
    let line = line.trim();
    if line.starts_with("Starting Shiny app on ") {
        Some("Starting Shiny application...".to_owned())
    } else if line == "Installing Python package dependencies..." {
        Some(line.to_owned())
    } else {
        package_message(line)
            .or_else(|| r_launch::starting_message(line))
            .or_else(|| py_launch::starting_message(line))
    }
}

/// `n` and `m` of a build's step `n` of `m`.
fn build_step(line: &str) -> Option<(u32, u32)> {
    let count = if let Some(rest) = line.strip_prefix('[') {
        // `[2/5]`, or `[<stage> 2/5]`.
        rest.split_once(']')?.0.rsplit(' ').next()?
    } else {
        let rest = line
            .strip_prefix("STEP ")
            .or_else(|| line.strip_prefix("Step "))?;
        rest.split([' ', ':']).next()?
    };
    let (step, steps) = count.split_once('/')?;
    let (step, steps) = (step.parse().ok()?, steps.parse().ok()?);
    (1..=steps).contains(&step).then_some((step, steps))
}

/// `Installing <package>...` for the line R or pip prints when it begins with
/// a package.
fn package_message(line: &str) -> Option<String> {
    let name = if let Some(rest) = line.strip_prefix("* installing *") {
        let rest = rest.split_once("* package ")?.1;
        rest.trim_start_matches(['\'', '\u{2018}'])
            .split(['\'', '\u{2019}', ' '])
            .next()?
    } else {
        line.strip_prefix("Collecting ")?
            .split([' ', '<', '>', '=', '!', '~', ';', '[', '@'])
            .next()?
    };
    (!name.is_empty()).then(|| format!("Installing {name}..."))
}

/// Whether `text` is one or more digits.
fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// A message as a status shows it: its first
/// [`BUILD_LINE_CHARS`] characters.
pub fn status_text(line: &str) -> String {
    line.chars().take(BUILD_LINE_CHARS).collect()
}

// --- Log lines ---

/// DEBUG `Container engine: <absolute path>`.
pub fn engine_line(program: &Path) -> String {
    format!("Container engine: {}", program.display())
}

/// DEBUG `Container host: <host>`, given `Host::describe()`, which is
/// `podman default connection` for Podman's default connection.
pub fn host_line(described: &str) -> String {
    format!("Container host: {described}")
}

/// DEBUG `Image <image> is current (label <hash>)`.
pub fn image_current_line(image: &str, hash: &str) -> String {
    format!("Image {image} is current (label {hash})")
}

/// DEBUG `Image <image> needs a build (label <found, or none>, want
/// <hash>)`.
pub fn image_needs_build_line(image: &str, found: Option<&str>, want: &str) -> String {
    let found = found.unwrap_or("none");
    format!("Image {image} needs a build (label {found}, want {want})")
}

/// DEBUG `Running: <engine> <arguments joined by spaces>`.
pub fn running_line(engine: &str, args: &[OsString]) -> String {
    format!("Running: {engine} {}", args_text(args))
}

/// INFO `Removed leftover container <id>`.
pub fn leftover_removed_line(id: &str) -> String {
    format!("Removed leftover container {id}")
}

/// WARN, on Linux only, for a Docker below 28.
pub fn docker_below_28_line(version: &str) -> String {
    format!(
        "Docker {version} lets other machines on your local network reach this app's port; \
         Docker 28 or newer does not. Update Docker."
    )
}

/// WARN `Could not remove container <id>: <stderr>`, the stderr
/// without the whitespace around it.
pub fn could_not_remove_line(id: &str, stderr: &str) -> String {
    format!("Could not remove container {id}: {}", stderr.trim())
}

/// WARN `Container <id> was not removed within <N>; removing it in the
/// background`, with the container's name where no ID is known and
/// `<N>` from `format_seconds` of `limit`.
pub fn not_removed_line(id_or_name: &str, limit: Duration) -> String {
    let ms = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
    format!(
        "Container {id_or_name} was not removed within {}; removing it in the background",
        format_seconds(ms)
    )
}

#[cfg(test)]
mod tests {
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
}
