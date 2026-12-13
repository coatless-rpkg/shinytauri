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
mod tests {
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
}
