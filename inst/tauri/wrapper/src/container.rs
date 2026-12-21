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
#[path = "unit_tests/container.rs"]
mod tests;
