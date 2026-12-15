//! A fake `python3` for the wrapper's tests.
//!
//! It reads `fake-py.json` from its own folder and appends lines to a log:
//! the file `log` names, else `fake-py.log` beside it. Every run first logs,
//! in one write, its working folder as the OS gives it (`cwd <folder>`), the
//! three Python variables a test checks (`env PYTHONPATH=<v> PYTHONHOME=<v>
//! PYTHONDONTWRITEBYTECODE=<v>`, `unset` when absent), its pid (`pid <pid>`)
//! and its whole argument list, its own path first (`argv <args>`).
//!
//! It answers `--version`, the version one-liner, `-m venv`, the package
//! check (`<folder>/check.py`, logged as `check <working folder>`, then
//! `mode <octal>` on Unix), `-m pip install` (logged as `pip <args>`, then
//! `target exists` or `target missing` with `--target`) and `-m shiny run`.
//! For the last, the `mode` setting (or `FAKE_PY_MODE` in the environment)
//! says what it does, as the fake `Rscript`'s does. The specs pip installs
//! are listed in `fake-py-installed.txt` beside the log, and later checks
//! leave them out.

use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

/// How long the hung version probe sleeps: longer than its 30 s limit.
const HANG: Duration = Duration::from_secs(60);

/// How long a hung venv, check or pip sleeps: longer than any of their
/// limits.
const LONG_HANG: Duration = Duration::from_secs(60 * 60);

/// The settings file next to the fake.
const SETTINGS: &str = "fake-py.json";

/// The file, next to the log, listing the specs pip installed.
const INSTALLED: &str = "fake-py-installed.txt";

/// The pip options that take a value.
const PIP_VALUE_OPTIONS: [&str; 6] = [
    "--only-binary",
    "-i",
    "--index-url",
    "--extra-index-url",
    "--target",
    "-t",
];

#[derive(Deserialize)]
#[serde(default)]
struct Settings {
    version: String,
    version_fails: bool,
    version_hangs: bool,
    venv: String,
    venv_lines: Vec<String>,
    check: String,
    missing: Vec<String>,
    pip: String,
    pip_lines: Vec<String>,
    mode: String,
    stderr: Vec<String>,
    lifetime_ms: u64,
    log: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            version: "3.12.7".to_owned(),
            version_fails: false,
            version_hangs: false,
            venv: "ok".to_owned(),
            venv_lines: Vec::new(),
            check: "ok".to_owned(),
            missing: Vec::new(),
            pip: "ok".to_owned(),
            pip_lines: Vec::new(),
            mode: "serve".to_owned(),
            stderr: Vec::new(),
            lifetime_ms: 60_000,
            log: None,
        }
    }
}

/// One run of the fake: its settings, as read and as JSON, and its log.
struct Fake {
    settings: Settings,
    /// The settings file as JSON, which a venv copies.
    raw: Value,
    log: PathBuf,
}

fn main() {
    let fake = Fake::read();
    let argv: Vec<String> = env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    fake.log_header(&argv);
    let args: Vec<&str> = argv.iter().skip(1).map(String::as_str).collect();
    match args.as_slice() {
        ["--version"] => out(&format!("Python {}\n", fake.settings.version)),
        ["-c", code] if code.contains("sys.version_info") => fake.version_probe(),
        ["-m", "venv", rest @ ..] => fake.venv(rest),
        ["-m", "pip", "install", rest @ ..] => fake.pip(&args, rest),
        ["-m", "shiny", "run", rest @ ..] => fake.run(rest),
        [script] if Path::new(script).file_name() == Some("check.py".as_ref()) => fake.check(),
        _ => {
            fake.log(&format!("unknown {}", args.join(" ")));
            say(&format!("fake python: cannot run {args:?}"));
            process::exit(2);
        }
    }
}

impl Fake {
    /// The settings in `fake-py.json` beside the fake, or the defaults when
    /// there is no such file. A file that cannot be read ends the run.
    fn read() -> Fake {
        let path = sibling(SETTINGS);
        let raw = match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|err| {
                say(&format!(
                    "fake python: cannot read {}: {err}",
                    path.display()
                ));
                process::exit(3);
            }),
            Err(_) => Value::Object(serde_json::Map::new()),
        };
        let settings: Settings = serde_json::from_value(raw.clone()).unwrap_or_else(|err| {
            say(&format!(
                "fake python: cannot read {}: {err}",
                path.display()
            ));
            process::exit(3);
        });
        let log = settings
            .log
            .clone()
            .unwrap_or_else(|| sibling("fake-py.log"));
        Fake { settings, raw, log }
    }

    /// Logs the working folder, the three Python variables, the pid and the
    /// arguments, in one write so the four lines stay together.
    fn log_header(&self, argv: &[String]) {
        let cwd = match env::current_dir() {
            Ok(dir) => dir.display().to_string(),
            Err(err) => format!("unknown ({err})"),
        };
        let var = |name: &str| {
            env::var_os(name).map_or_else(
                || "unset".to_owned(),
                |value| value.to_string_lossy().into_owned(),
            )
        };
        self.log(&format!(
            "cwd {cwd}\nenv PYTHONPATH={} PYTHONHOME={} PYTHONDONTWRITEBYTECODE={}\npid {}\nargv {}",
            var("PYTHONPATH"),
            var("PYTHONHOME"),
            var("PYTHONDONTWRITEBYTECODE"),
            process::id(),
            argv.join(" ")
        ));
    }

    /// The version one-liner: the version, a failure or a hang.
    fn version_probe(&self) {
        if self.settings.version_hangs {
            thread::sleep(HANG);
        } else if self.settings.version_fails {
            say("SyntaxError: invalid syntax");
            process::exit(1);
        } else {
            out(&format!("{}\n", self.settings.version));
        }
    }

    /// `-m venv [--clear] --system-site-packages <dir>`. With `venv` `ok`
    /// it empties `<dir>` for `--clear`, then puts a copy of itself there as
    /// the venv's interpreter, with a copy of its settings that logs to the
    /// same file. The other modes (each that places the interpreter empties
    /// `<dir>` first for `--clear`):
    /// - `fail`: prints `venv_lines` to stderr and exits 1;
    /// - `hang`: hangs before making anything;
    /// - `half`: places the interpreter, then hangs, as CPython does in
    ///   ensurepip, after `setup_python` has placed it;
    /// - `half-ignore-term`: the same, ignoring SIGTERM on Unix, so a stop
    ///   ends it only once its grace has passed;
    /// - `fail-locked`: places the interpreter, makes its folder read-only
    ///   on Unix so it cannot be deleted, then fails as `fail` does.
    fn venv(&self, rest: &[&str]) {
        let Some(dir) = rest.last().map(PathBuf::from) else {
            say("fake python: -m venv needs a folder");
            process::exit(2);
        };
        let clear = rest.contains(&"--clear");
        match self.settings.venv.as_str() {
            "ok" => {
                self.make_venv(&dir, clear);
            }
            "fail" => self.venv_fails(),
            "hang" => thread::sleep(LONG_HANG),
            "half" | "half-ignore-term" => {
                if self.settings.venv == "half-ignore-term" {
                    ignore_term();
                }
                self.make_venv(&dir, clear);
                thread::sleep(LONG_HANG);
            }
            "fail-locked" => {
                let bin = self.make_venv(&dir, clear);
                lock_folder(&bin);
                self.venv_fails();
            }
            other => {
                say(&format!("fake python: unknown venv mode {other}"));
                process::exit(2);
            }
        }
    }

    /// Prints `venv_lines` to stderr and exits 1.
    fn venv_fails(&self) -> ! {
        for line in &self.settings.venv_lines {
            say(line);
        }
        process::exit(1);
    }

    /// `<dir>/bin/python3`, or `<dir>\Scripts\python.exe`, as a copy of this
    /// program (a hard link where the system allows one), with
    /// `fake-py.json` beside it, after emptying `<dir>` for `clear`. Gives
    /// the folder that holds them.
    fn make_venv(&self, dir: &Path, clear: bool) -> PathBuf {
        if clear {
            let _ = fs::remove_dir_all(dir);
        }
        let (folder, exe) = if cfg!(windows) {
            ("Scripts", "python.exe")
        } else {
            ("bin", "python3")
        };
        let bin = dir.join(folder);
        let made = fs::create_dir_all(&bin).and_then(|()| {
            let me = env::current_exe()?;
            let python = bin.join(exe);
            if cfg!(windows) || fs::hard_link(&me, &python).is_err() {
                fs::copy(&me, &python)?;
            }
            let mut settings = self.raw.clone();
            settings["log"] = Value::from(self.log.to_string_lossy().into_owned());
            fs::write(bin.join(SETTINGS), settings.to_string())
        });
        if let Err(err) = made {
            say(&format!(
                "fake python: cannot make a venv in {}: {err}",
                dir.display()
            ));
            process::exit(1);
        }
        bin
    }

    /// The package check: logs `check <its working folder>` and, on Unix,
    /// `mode <that folder's permission bits in octal>`, then prints
    /// `missing`, less what pip installed, as a JSON list (`ok`); or fails,
    /// or hangs.
    fn check(&self) {
        let (cwd, mode) = match env::current_dir() {
            Ok(dir) => (dir.display().to_string(), mode_line(&dir)),
            Err(err) => (format!("unknown ({err})"), None),
        };
        let mode = mode.map_or_else(String::new, |line| format!("\n{line}"));
        self.log(&format!("check {cwd}{mode}"));
        match self.settings.check.as_str() {
            "ok" => {
                let installed = self.installed();
                let missing: Vec<&String> = self
                    .settings
                    .missing
                    .iter()
                    .filter(|name| !installed.contains(&normalize(name)))
                    .collect();
                let list = serde_json::to_string(&missing).expect("a list of names as JSON");
                out(&format!("{list}\n"));
            }
            "fail" => {
                say("Traceback (most recent call last):\nImportError: cannot import name 'json'");
                process::exit(1);
            }
            "hang" => thread::sleep(LONG_HANG),
            other => {
                say(&format!("fake python: unknown check mode {other}"));
                process::exit(2);
            }
        }
    }

    /// `-m pip install <rest>`: logs `pip <args>`, every argument after the
    /// fake's own path, and with `--target <folder>`, `target exists` or
    /// `target missing`, as that folder is when pip starts; then records the
    /// specs as installed, fails with `pip_lines`, or hangs.
    fn pip(&self, args: &[&str], rest: &[&str]) {
        let target = option(rest, "--target").map_or_else(String::new, |folder| {
            let state = if Path::new(folder).is_dir() {
                "exists"
            } else {
                "missing"
            };
            format!("\ntarget {state}")
        });
        self.log(&format!("pip {}{target}", args.join(" ")));
        match self.settings.pip.as_str() {
            "ok" => {
                let names: String = pip_specs(rest)
                    .iter()
                    .map(|spec| format!("{}\n", normalize(spec_name(spec))))
                    .collect();
                append(&self.installed_file(), &names);
            }
            "fail" => {
                for line in &self.settings.pip_lines {
                    say(line);
                }
                process::exit(1);
            }
            "hang" => thread::sleep(LONG_HANG),
            other => {
                say(&format!("fake python: unknown pip mode {other}"));
                process::exit(2);
            }
        }
    }

    /// The normalized names pip has installed.
    fn installed(&self) -> Vec<String> {
        fs::read_to_string(self.installed_file())
            .map(|text| text.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    fn installed_file(&self) -> PathBuf {
        self.log.with_file_name(INSTALLED)
    }

    /// `-m shiny run ... --port <N> --app-dir <D> ...`: logs `run <pid>
    /// <N> <D>`, prints `stderr`, then does what the mode says.
    fn run(&self, rest: &[&str]) {
        let port = option(rest, "--port").and_then(|port| port.parse::<u16>().ok());
        let (Some(port), Some(app)) = (port, option(rest, "--app-dir")) else {
            say(&format!(
                "fake python: cannot read the port or app folder in {rest:?}"
            ));
            process::exit(2);
        };
        self.log(&format!("run {} {port} {app}", process::id()));
        for line in &self.settings.stderr {
            say(line);
        }
        let lifetime = Duration::from_millis(self.settings.lifetime_ms);
        thread::spawn(move || {
            thread::sleep(lifetime);
            process::exit(0);
        });

        let mode = env::var("FAKE_PY_MODE").unwrap_or_else(|_| self.settings.mode.clone());
        match mode.as_str() {
            "serve" => self.serve(port),
            "hang" => loop {
                thread::sleep(HANG);
            },
            "crash" => {
                say("ModuleNotFoundError: No module named 'shiny'");
                process::exit(1);
            }
            "exit0" => process::exit(0),
            "signal" => kill_self(),
            "ignore-term" => {
                ignore_term();
                self.serve(port);
            }
            "child" => {
                self.start_child();
                self.serve(port);
            }
            other => {
                say(&format!("fake python: unknown mode {other}"));
                process::exit(2);
            }
        }
    }

    /// Binds the port as Shiny does and answers every request with 404.
    fn serve(&self, port: u16) -> ! {
        let listener = match TcpListener::bind(("127.0.0.1", port)) {
            Ok(listener) => listener,
            Err(err) => {
                say(&format!(
                    "ERROR:    [Errno 48] error while attempting to bind on address ('127.0.0.1', {port}): {err}"
                ));
                process::exit(1);
            }
        };
        for stream in listener.incoming().flatten() {
            let log = self.log.clone();
            thread::spawn(move || answer(&stream, &log));
        }
        process::exit(0);
    }

    /// Starts a copy of this program that hangs, in this program's process
    /// group or Job Object, and logs its pid.
    fn start_child(&self) {
        let exe = env::current_exe().expect("the fake's own path");
        let mut command = Command::new(exe);
        command
            .args(env::args_os().skip(1))
            .env("FAKE_PY_MODE", "hang");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        match command.spawn() {
            Ok(mut child) => {
                self.log(&format!("child {}", child.id()));
                thread::spawn(move || child.wait());
            }
            Err(err) => {
                say(&format!("fake python: cannot start a child: {err}"));
                process::exit(1);
            }
        }
    }

    /// Appends a line to the log, in one write so lines from several
    /// processes do not mix.
    fn log(&self, line: &str) {
        append(&self.log, &format!("{line}\n"));
    }
}

/// The value after `name` in `args`.
fn option<'a>(args: &[&'a str], name: &str) -> Option<&'a str> {
    let at = args.iter().position(|arg| *arg == name)?;
    args.get(at + 1).copied()
}

/// The specs in pip's arguments: what is left once every option, and the
/// value of each option that takes one, is left out.
fn pip_specs<'a>(rest: &[&'a str]) -> Vec<&'a str> {
    let mut specs = Vec::new();
    let mut args = rest.iter();
    while let Some(arg) = args.next() {
        if PIP_VALUE_OPTIONS.contains(arg) {
            args.next();
        } else if !arg.starts_with('-') {
            specs.push(*arg);
        }
    }
    specs
}

/// The package name of a requirement spec: the text before the first of
/// `>=<!~;@[,(` or a space.
fn spec_name(spec: &str) -> &str {
    spec.split(['>', '=', '<', '!', '~', ';', '@', '[', ',', '(', ' '])
        .next()
        .unwrap_or_default()
}

/// A package name in lower case, with each run of `-`, `_` or `.` made one
/// `-`.
fn normalize(name: &str) -> String {
    let mut joined = String::with_capacity(name.len());
    let mut in_run = false;
    for c in name.trim().chars() {
        let separator = matches!(c, '-' | '_' | '.');
        if !separator {
            joined.push(c);
        } else if !in_run {
            joined.push('-');
        }
        in_run = separator;
    }
    joined.to_lowercase()
}

fn answer(stream: &TcpStream, log: &Path) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if !matches!(reader.read_line(&mut request_line), Ok(n) if n > 0) {
        return;
    }
    let mut header = String::new();
    loop {
        header.clear();
        match reader.read_line(&mut header) {
            Ok(0) | Err(_) => break,
            Ok(_) if header.trim_end().is_empty() => break,
            Ok(_) => {}
        }
    }
    append(log, &format!("request {}\n", request_line.trim_end()));
    let body = "Not Found";
    let response = format!(
        "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = stream;
    let _ = stream.write_all(response.as_bytes());
}

/// Makes `dir` read-only, so nothing in it can be deleted (Unix only; a
/// test makes it writable again).
#[cfg(unix)]
fn lock_folder(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Err(err) = fs::set_permissions(dir, fs::Permissions::from_mode(0o555)) {
        say(&format!(
            "fake python: cannot lock {}: {err}",
            dir.display()
        ));
        process::exit(1);
    }
}

#[cfg(not(unix))]
fn lock_folder(_dir: &Path) {}

/// `mode <octal>`: the permission bits of `dir` (the 0700 check folder).
#[cfg(unix)]
fn mode_line(dir: &Path) -> Option<String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(dir).ok()?.permissions().mode() & 0o7777;
    Some(format!("mode {mode:o}"))
}

/// Windows has no permission bits to log.
#[cfg(not(unix))]
fn mode_line(_dir: &Path) -> Option<String> {
    None
}

#[cfg(unix)]
fn ignore_term() {
    // SAFETY: setting a signal to be ignored runs no code in the handler.
    unsafe {
        libc::signal(libc::SIGTERM, libc::SIG_IGN);
    }
}

#[cfg(not(unix))]
fn ignore_term() {}

#[cfg(unix)]
fn kill_self() -> ! {
    thread::sleep(Duration::from_millis(100));
    // SAFETY: kill only sends a signal, here to this process.
    unsafe {
        libc::kill(libc::getpid(), libc::SIGKILL);
    }
    loop {
        thread::sleep(HANG);
    }
}

#[cfg(not(unix))]
fn kill_self() -> ! {
    say("fake python: mode signal needs Unix");
    process::exit(1);
}

/// A file next to this program.
fn sibling(name: &str) -> PathBuf {
    env::current_exe()
        .expect("the fake's own path")
        .with_file_name(name)
}

/// Appends `text` to `path` in one write.
fn append(path: &Path, text: &str) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(text.as_bytes());
    }
}

/// Writes a line to stderr, ignoring a closed pipe.
fn say(line: &str) {
    let _ = io::stderr().write_all(format!("{line}\n").as_bytes());
}

fn out(text: &str) {
    let mut stdout = io::stdout();
    let _ = stdout.write_all(text.as_bytes());
    let _ = stdout.flush();
}
