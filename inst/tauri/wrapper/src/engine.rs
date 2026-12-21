//! Finding the container engine's program, the Docker sockets tried for its
//! host, the environment every engine command starts with, and the reading of
//! Docker's server JSON for the probe. Nothing here runs an engine command:
//! the container backend does, with these answers.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::container::{EngineKind, docker_below_28_line};
use crate::process::{ChildSpec, user_env_changes};
use crate::r_launch::Os;

/// The named pipes Docker Desktop listens on, tried in this order on
/// Windows when `docker context inspect` names no host.
pub const WINDOWS_PIPES: [&str; 2] = [
    "npipe:////./pipe/docker_engine",
    "npipe:////./pipe/dockerDesktopLinuxEngine",
];

/// The system's Docker socket, tried after `DOCKER_HOST`.
const SYSTEM_SOCKET: &str = "unix:///var/run/docker.sock";

/// The folders under the real home that macOS searches after the PATH:
/// Docker Desktop's and Rancher Desktop's.
const MAC_HOME_DIRS: [&str; 2] = [".docker/bin", ".rd/bin"];

/// The fixed folders that macOS searches after those under the home:
/// Homebrew's two and the Podman installer's.
const MAC_DIRS: [&str; 3] = ["/usr/local/bin", "/opt/homebrew/bin", "/opt/podman/bin"];

/// The folder inside Docker Desktop's bundle, searched last, for `docker`
/// only.
const DOCKER_APP_DIR: &str = "/Applications/Docker.app/Contents/Resources/bin";

/// What [`ServerInfo::line`] prints for a member Docker did not give.
const UNKNOWN: &str = "unknown";

/// The first Docker major version that keeps ports published to localhost
/// from other machines on the network.
const SAFE_DOCKER_MAJOR: u64 = 28;

// --- The engine and its children's environment ---

/// The host that engine commands talk to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Host {
    /// A socket, pipe or other URL, given to every engine command in the
    /// engine's host variable.
    Url(String),
    /// Podman's own default connection, which needs no variable.
    PodmanDefault,
}

impl Host {
    /// The URL, or `podman default connection`, for the `Container host:`
    /// line.
    pub fn describe(&self) -> String {
        match self {
            Host::Url(url) => url.clone(),
            Host::PodmanDefault => "podman default connection".to_owned(),
        }
    }
}

/// The engine a start drives: its kind, the absolute path of its program,
/// the host once one is found, and the PATH it was found on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Engine {
    pub kind: EngineKind,
    pub program: PathBuf,
    pub host: Option<Host>,
    /// The inherited PATH, with an AppImage's additions removed on Linux
    /// ([`EngineDiscovery::from_env`]).
    pub path: Option<OsString>,
}

impl Engine {
    /// The engine command with `args`: the program by its absolute path,
    /// with [`Engine::env`]'s changes to the inherited environment.
    pub fn spec(&self, args: Vec<OsString>) -> ChildSpec {
        ChildSpec::new(self.program.as_os_str())
            .args(args)
            .envs(self.env())
    }

    /// The changes every engine command makes to the inherited environment, in
    /// this order: `PATH` is the program's folder, then the entries of
    /// [`Engine::path`], so that the CLI finds its credential helper by name;
    /// and for a host URL, `DOCKER_HOST` (Docker) or `CONTAINER_HOST` (Podman)
    /// is that URL. Podman's default connection, and no host, leave both host
    /// variables as inherited.
    pub fn env(&self) -> Vec<(OsString, Option<OsString>)> {
        let mut env = Vec::new();
        if let Some(path) = self.search_path() {
            env.push((OsString::from("PATH"), Some(path)));
        }
        if let Some(Host::Url(url)) = &self.host {
            env.push((
                OsString::from(self.kind.host_var()),
                Some(OsString::from(url)),
            ));
        }
        env
    }

    /// The program's folder, then the entries of [`Engine::path`], joined
    /// with [`std::env::join_paths`]; `None` when there is neither. A folder
    /// that holds the system's separator cannot be joined, and then the
    /// inherited PATH stays as it is.
    fn search_path(&self) -> Option<OsString> {
        let folder = self
            .program
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty());
        let inherited = self.path.as_deref().filter(|path| !path.is_empty());
        let entries = folder
            .map(Path::to_path_buf)
            .into_iter()
            .chain(inherited.into_iter().flat_map(std::env::split_paths));
        match std::env::join_paths(entries) {
            Ok(joined) => Some(joined).filter(|joined| !joined.is_empty()),
            Err(_) => inherited.map(OsStr::to_os_string),
        }
    }
}

// --- Finding the program and the Docker sockets ---

/// Where to look for the engine's program and Docker's sockets. The
/// backend takes it as a test hook, as the R backend takes
/// `RDiscovery`, so a test finds the fake engine without changing the PATH
/// of its own process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineDiscovery {
    /// The system whose program names and fixed folders to use.
    pub os: Os,
    /// The PATH to search, which engine commands also inherit.
    pub path: Option<OsString>,
    /// Whether macOS's fixed folders follow the PATH.
    pub fixed_dirs: bool,
    /// The real home, never `SHINYTAURI_HOME`: macOS's folders under
    /// it and the sockets name it.
    pub home: PathBuf,
    /// `DOCKER_HOST`, the first socket tried.
    pub docker_host: Option<OsString>,
    /// The system's sockets, tried after `DOCKER_HOST`.
    pub system_sockets: Vec<String>,
}

impl EngineDiscovery {
    /// This system, as the wrapper's environment describes it.
    pub fn system() -> EngineDiscovery {
        EngineDiscovery::from_env(Os::current(), |name| std::env::var_os(name))
    }

    /// The discovery for `os` with `var` reading the environment: the PATH, on
    /// Linux without an AppImage's additions, so that neither the search nor
    /// an engine command sees the image's folders; macOS's fixed folders; the
    /// real home, or the temporary folder when there is none; `DOCKER_HOST`;
    /// and the system socket.
    pub fn from_env(os: Os, var: impl Fn(&str) -> Option<OsString>) -> EngineDiscovery {
        let scrubbed = user_env_changes(os, &var)
            .into_iter()
            .find(|(name, _)| name == "PATH");
        let path = match scrubbed {
            Some((_, path)) => path,
            None => var("PATH"),
        };
        EngineDiscovery {
            os,
            path,
            fixed_dirs: true,
            home: std::env::home_dir().unwrap_or_else(std::env::temp_dir),
            docker_host: var("DOCKER_HOST"),
            system_sockets: vec![SYSTEM_SOCKET.to_owned()],
        }
    }
}

/// The engine's program file on `os`: on Windows only the `.exe`, never a
/// `.cmd` or `.bat`.
pub fn program_file(kind: EngineKind, os: Os) -> &'static str {
    match (kind, os) {
        (EngineKind::Docker, Os::Windows) => "docker.exe",
        (EngineKind::Podman, Os::Windows) => "podman.exe",
        (kind, Os::Mac | Os::Linux) => kind.name(),
    }
}

/// The folders searched for the engine's program, in order: the
/// absolute entries of `path`; then, on macOS with `fixed_dirs`,
/// `<home>/.docker/bin`, `<home>/.rd/bin`, `/usr/local/bin`,
/// `/opt/homebrew/bin`, `/opt/podman/bin` and, for Docker, the bin folder
/// inside `Docker.app`. A relative or empty entry is skipped, since it
/// would name a folder under the wrapper's own working folder.
pub fn search_dirs(
    kind: EngineKind,
    os: Os,
    path: Option<&OsStr>,
    home: &Path,
    fixed_dirs: bool,
) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = path
        .into_iter()
        .flat_map(std::env::split_paths)
        .filter(|dir| dir.is_absolute())
        .collect();
    if os == Os::Mac && fixed_dirs {
        dirs.extend(MAC_HOME_DIRS.iter().map(|dir| home.join(dir)));
        dirs.extend(MAC_DIRS.iter().map(PathBuf::from));
        if kind == EngineKind::Docker {
            dirs.push(PathBuf::from(DOCKER_APP_DIR));
        }
    }
    dirs
}

/// The first `<dir>/<program file>` of [`search_dirs`] that is a file, or
/// one reached through a link.
pub fn find_program(kind: EngineKind, d: &EngineDiscovery) -> Option<PathBuf> {
    let file = program_file(kind, d.os);
    search_dirs(kind, d.os, d.path.as_deref(), &d.home, d.fixed_dirs)
        .into_iter()
        .map(|dir| dir.join(file))
        .find(|program| program.is_file())
}

/// The sockets tried for Docker on macOS and Linux, in order, as shinyelectron
/// does: `DOCKER_HOST` when it is set and not empty, the system's sockets,
/// then `unix://<home>/.docker/run/docker.sock` and
/// `unix://<home>/.colima/docker.sock`. The first whose [`socket_file`] exists
/// is the host.
pub fn docker_sockets(d: &EngineDiscovery) -> Vec<String> {
    let home = d.home.display();
    d.docker_host
        .iter()
        .map(|host| host.to_string_lossy().into_owned())
        .filter(|host| !host.is_empty())
        .chain(d.system_sockets.iter().cloned())
        .chain([
            format!("unix://{home}/.docker/run/docker.sock"),
            format!("unix://{home}/.colima/docker.sock"),
        ])
        .collect()
}

/// The file whose existence is checked for a socket URL: the URL with its
/// first `unix://` removed, wherever it is, as upstream's `replace` does; any
/// other URL as it is.
pub fn socket_file(url: &str) -> String {
    url.replacen("unix://", "", 1)
}

// --- Docker's server ---

/// The members of `docker version --format {{json .Server}}` that the probe
/// reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerInfo {
    pub os: Option<String>,
    pub version: Option<String>,
}

impl ServerInfo {
    /// `<os> <version>`, with `unknown` for a member Docker did not give,
    /// for the `Container engine server:` line.
    pub fn line(&self) -> String {
        format!(
            "{} {}",
            self.os.as_deref().unwrap_or(UNKNOWN),
            self.version.as_deref().unwrap_or(UNKNOWN)
        )
    }

    /// Whether the daemon runs Windows containers.
    pub fn is_windows(&self) -> bool {
        self.os.as_deref() == Some("windows")
    }
}

/// The server in the probe's stdout, read leniently:
/// the last non-empty line, so that a warning line before it is passed
/// over, read as JSON. `Os` and `Version` are taken when they are text
/// that is not empty; any other shape, `null` or a line that is not JSON
/// gives neither, and never fails the probe.
pub fn parse_server(stdout: &str) -> ServerInfo {
    let line = stdout.lines().map(str::trim).rfind(|line| !line.is_empty());
    let Some(Ok(Value::Object(server))) = line.map(serde_json::from_str::<Value>) else {
        return ServerInfo::default();
    };
    let text = |name: &str| {
        server
            .get(name)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    ServerInfo {
        os: text("Os"),
        version: text("Version"),
    }
}

/// Whether a Docker version reads below 28: one leading `v`
/// is dropped, and the digits before the first other character are the
/// major version. A version whose major does not read is not below 28.
pub fn older_than_28(version: &str) -> bool {
    let version = version.strip_prefix('v').unwrap_or(version);
    let digits = version
        .find(|c: char| !c.is_ascii_digit())
        .map_or(version, |end| &version[..end]);
    digits
        .parse::<u64>()
        .is_ok_and(|major| major < SAFE_DOCKER_MAJOR)
}

/// The WARN line for a Docker daemon on Linux whose version reads below
/// 28, whose ports published to localhost other machines on the network
/// can reach; `None` on other systems, for a newer version, or when the
/// server gave none. The start logs it and goes on.
pub fn old_docker_warning(os: Os, server: &ServerInfo) -> Option<String> {
    let version = server.version.as_deref()?;
    (os == Os::Linux && older_than_28(version)).then(|| docker_below_28_line(version))
}

#[cfg(test)]
#[path = "unit_tests/engine.rs"]
mod tests;
