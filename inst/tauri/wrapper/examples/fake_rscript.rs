//! A fake `Rscript` for the wrapper's tests.
//!
//! It reads `fake-r.json` from its own folder, so each test copies it into a
//! temporary folder with its own settings, and appends a line about every
//! run to `fake-r.log` there, after the `cwd`, `env` and `pid` lines every
//! run writes. It answers `--version`, the installer's code file (`Rscript
//! <file>`), the BiocVersion probe and the package check (each with or
//! without a library argument after the code), the version probe and
//! `shiny::runApp()` code; for `runApp` the `mode` setting (or `FAKE_R_MODE`
//! in the environment) says what it does. A package the installer installs
//! is listed in `fake-r-installed.txt` there, and later checks leave it out.
//! With `install: "gate"`, each install waits for a `release-<pkg>` file
//! there before it installs. With `install: "child"` or
//! `"child-ignores-term"`, the installer starts a process that sleeps, as R
//! starts `R CMD INSTALL`, and hangs.

use std::collections::HashMap;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{self, Command};
#[cfg(unix)]
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::json;

/// How long the hung version probe and package check sleep.
const HANG: Duration = Duration::from_secs(60);

/// How long the hung BiocVersion probe and installer sleep: longer than the
/// installer's 30-minute limit.
const LONG_HANG: Duration = Duration::from_secs(60 * 60);

/// What the `install` line names R's default library as.
const DEFAULT_LIB: &str = ".libPaths()[1L]";

/// The file, next to the fake, listing the packages the installer installed.
const INSTALLED: &str = "fake-r-installed.txt";

/// How often a gated install looks for its release.
const GATE_POLL: Duration = Duration::from_millis(20);

/// The first argument of the process the installer starts in the `child`
/// modes; the second says whether it ignores SIGTERM (`ignores-term`).
const CHILD_FLAG: &str = "--fake-r-child";

/// The prefix of the folders R keeps while it installs a package.
const R_LOCK_PREFIX: &str = "00LOCK-";

/// The parent process this run had when it started (Unix): a gated install
/// ends once that process has gone.
#[cfg(unix)]
static PARENT: OnceLock<libc::pid_t> = OnceLock::new();

#[derive(Deserialize)]
#[serde(default)]
struct Settings {
    version: String,
    version_fails: bool,
    version_hangs: bool,
    missing: Vec<String>,
    check: String,
    mode: String,
    stderr: Vec<String>,
    lifetime_ms: u64,
    install: String,
    install_lines: Vec<String>,
    install_stream: String,
    /// Packages the installer finds installed but too old, so the
    /// install-once term does not skip them.
    outdated: Vec<String>,
    /// For each package, the packages its install also installs.
    brings: HashMap<String, Vec<String>>,
    /// Unix: the installer sets its code file's folder to 0500 before it
    /// exits, so the file cannot be removed.
    lock_code_folder: bool,
    /// How long a gated install waits for its release before it exits 1.
    gate_limit_ms: u64,
    biocversion: String,
    biocversion_hangs: bool,
    biocversion_preamble: Vec<String>,
    biocversion_default_only: bool,
    check_preamble: Vec<String>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            version: "4.6.2".to_owned(),
            version_fails: false,
            version_hangs: false,
            missing: Vec::new(),
            check: "ok".to_owned(),
            mode: "serve".to_owned(),
            stderr: Vec::new(),
            lifetime_ms: 60_000,
            install: "ok".to_owned(),
            install_lines: Vec::new(),
            install_stream: "both".to_owned(),
            outdated: Vec::new(),
            brings: HashMap::new(),
            lock_code_folder: false,
            gate_limit_ms: 120_000,
            biocversion: String::new(),
            biocversion_hangs: false,
            biocversion_preamble: Vec::new(),
            biocversion_default_only: false,
            check_preamble: Vec::new(),
        }
    }
}

fn main() {
    let args: Vec<String> = env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if let [flag, how] = args.as_slice()
        && flag == CHILD_FLAG
    {
        sleep_as_child(how == "ignores-term");
    }
    // SAFETY: getppid only reads this process's parent id.
    #[cfg(unix)]
    PARENT.get_or_init(|| unsafe { libc::getppid() });
    let settings = read_settings();
    let pid = process::id();
    log_folder_and_environment();
    match args.as_slice() {
        [flag] if flag == "--version" => {
            log(&format!("version-flag {pid}"));
            out(&format!(
                "Rscript (R) version {} (2026-10-29)\n",
                settings.version
            ));
        }
        [file] if !file.starts_with('-') => run_code_file(&settings, file),
        [flag, code, rest @ ..]
            if flag == "-e" && code.contains("packageVersion(\"BiocVersion\"") =>
        {
            let lib = rest.first();
            log(&with_library("biocversion", code, lib));
            biocversion(&settings, lib);
        }
        [flag, code, rest @ ..] if flag == "-e" && code.contains("installed.packages(") => {
            log(&with_library("check", code, rest.first()));
            package_check(&settings);
        }
        [flag, code] if flag == "-e" && code.contains("shiny::runApp(") => run_app(&settings, code),
        [flag, code] if flag == "-e" && code.contains("R.version$major") => {
            log(&format!("version-probe {pid}"));
            version_probe(&settings);
        }
        _ => {
            log(&format!("unknown {pid} {}", args.join(" ")));
            say(&format!("fake Rscript: cannot run {args:?}"));
            process::exit(2);
        }
    }
}

fn version_probe(settings: &Settings) {
    if settings.version_hangs {
        thread::sleep(HANG);
    } else if settings.version_fails {
        say("Error: object 'R.version' not found");
        process::exit(1);
    } else {
        // `cat()` ends without a newline.
        out(&settings.version);
    }
}

/// Logs the working folder, as the OS gives it, the two R variables a
/// bundled or downloaded R must run without and the one the installer runs
/// without, and this run's pid, in one write so the three lines stay
/// together.
fn log_folder_and_environment() {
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
    log(&format!(
        "cwd {cwd}\nenv R_PROFILE={} R_ENVIRON={} _R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_={}\npid {}",
        var("R_PROFILE"),
        var("R_ENVIRON"),
        var("_R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_"),
        process::id()
    ));
}

/// The log line `<name> <code>`, then `<name>-lib <lib>` when R was given a
/// library after the code (`commandArgs(TRUE)[1]`), in one text so the two
/// lines stay together.
fn with_library(name: &str, code: &str, lib: Option<&String>) -> String {
    match lib {
        Some(lib) => format!("{name} {code}\n{name}-lib {lib}"),
        None => format!("{name} {code}"),
    }
}

/// The package check. Lines a profile would print come first; the missing
/// names leave out what the installer has installed.
fn package_check(settings: &Settings) {
    for line in &settings.check_preamble {
        out(&format!("{line}\n"));
    }
    match settings.check.as_str() {
        "fail" => {
            say("Error in installed.packages() : cannot read the library");
            process::exit(1);
        }
        "hang" => thread::sleep(HANG),
        _ => {
            let installed = installed();
            let missing: Vec<&str> = settings
                .missing
                .iter()
                .map(String::as_str)
                .filter(|name| !installed.iter().any(|done| done == name))
                .collect();
            // `cat(..., sep = "\n")` puts no newline after the last name.
            out(&missing.join("\n"));
        }
    }
}

/// `Rscript <file>`: logs `code-file <file>`, then runs the code in it,
/// which must be the installer's.
fn run_code_file(settings: &Settings, file: &str) {
    log(&format!("code-file {file}"));
    let code = fs::read_to_string(file).unwrap_or_else(|err| {
        say(&format!("fake Rscript: cannot read {file}: {err}"));
        process::exit(2);
    });
    if !code.contains("loadNamespace(\"") {
        say(&format!("fake Rscript: {file} holds no installer"));
        process::exit(2);
    }
    install(settings, file, &code);
}

/// What the fake reads from an installer's code.
struct Installer {
    package: String,
    /// The target library, or `None` for R's default library.
    lib: Option<String>,
    /// The repositories, or `None` for `getOption("repos")`.
    repos: Option<Vec<String>>,
    pid_file: Option<String>,
    index_dir: Option<String>,
    /// Whether the install-once term is there.
    once: bool,
}

/// The installer in code `file` holds: logs `install <pkg> <lib>`, with
/// `.libPaths()[1L]` for R's default library, `installer <JSON>`, and for a
/// library the code names, `lock-dirs <names>` ([`lock_dirs`]); writes its
/// pid into the pid file, as R would; skips a package the install-once term
/// finds installed and not outdated (`install-skip <pkg>`); else prints
/// `install_lines` and does what `install` says: `gate` logs `gate <pkg>`
/// and installs as `ok` does once [`gate`] lets it; `child` and
/// `child-ignores-term` start a process that sleeps ([`start_child_as`]),
/// which ignores SIGTERM in the second, and hang.
fn install(settings: &Settings, file: &str, code: &str) {
    let Some(installer) = read_installer(code) else {
        say(&format!(
            "fake Rscript: cannot read the installer in {file}"
        ));
        process::exit(2);
    };
    let package = installer.package.as_str();
    let lib = installer.lib.as_deref().unwrap_or(DEFAULT_LIB);
    let fields = json!({
        "package": package,
        "lib": installer.lib,
        "repos": installer.repos,
        "pid_file": installer.pid_file,
        "index_dir": installer.index_dir,
        "once": installer.once,
        "file": file,
    });
    let mut lines = format!("install {package} {lib}\ninstaller {fields}");
    if let Some(lib) = &installer.lib {
        lines.push_str(&format!("\nlock-dirs {}", lock_dirs(lib)));
    }
    log(&lines);
    if let Some(pid_file) = &installer.pid_file {
        let _ = fs::write(pid_file, format!("{}\n", process::id()));
    }
    let installed = installed();
    if installer.once
        && installed.iter().any(|done| done == package)
        && !settings.outdated.iter().any(|old| old == package)
    {
        log(&format!("install-skip {package}"));
        leave(settings, file, 0);
    }
    for (index, line) in settings.install_lines.iter().enumerate() {
        match settings.install_stream.as_str() {
            "stdout" => out(&format!("{line}\n")),
            "stderr" => say(line),
            _ if index % 2 == 0 => out(&format!("{line}\n")),
            _ => say(line),
        }
    }
    match settings.install.as_str() {
        "ok" => install_ok(settings, file, package),
        "gate" => {
            log(&format!("gate {package}"));
            gate(settings, file, package);
            install_ok(settings, file, package);
        }
        "fail" => leave(settings, file, 1),
        "absent" => {
            say(&format!("Packages that did not install: {package}"));
            leave(settings, file, 1);
        }
        "load" => {
            say(&format!(
                "Error: package or namespace load failed for '{package}'"
            ));
            leave(settings, file, 1);
        }
        "hang" => thread::sleep(LONG_HANG),
        "child" => {
            start_child_as("sleeps");
            thread::sleep(LONG_HANG);
        }
        "child-ignores-term" => {
            start_child_as("ignores-term");
            thread::sleep(LONG_HANG);
        }
        "signal" if cfg!(unix) => kill_self(),
        "signal" => process::exit(3),
        other => {
            say(&format!("fake Rscript: unknown install mode {other}"));
            process::exit(2);
        }
    }
}

/// Lists `package`, and the packages `brings` names for it, as installed,
/// and ends the installer with 0.
fn install_ok(settings: &Settings, file: &str, package: &str) -> ! {
    let brought = settings.brings.get(package).into_iter().flatten();
    let names: String = std::iter::once(package)
        .chain(brought.map(String::as_str))
        .map(|name| format!("{name}\n"))
        .collect();
    append(&sibling(INSTALLED), &names);
    leave(settings, file, 0)
}

/// Waits for `release-<package>` beside the fake, looking every 20 ms. Without it, the installer exits 1 once `gate_limit_ms`
/// has passed or, on Unix, once its parent has gone, so a gated fake
/// never outlives a failed test for long.
fn gate(settings: &Settings, file: &str, package: &str) {
    let release = sibling(&format!("release-{package}"));
    let limit = Duration::from_millis(settings.gate_limit_ms);
    let started = Instant::now();
    while !release.exists() {
        if started.elapsed() >= limit {
            say(&format!("fake Rscript: {package} was not released"));
            leave(settings, file, 1);
        }
        if parent_gone() {
            leave(settings, file, 1);
        }
        thread::sleep(GATE_POLL);
    }
}

/// Whether this run's parent has ended: `getppid()` no longer gives the
/// pid it gave at the start.
#[cfg(unix)]
fn parent_gone() -> bool {
    // SAFETY: getppid only reads this process's parent id.
    let now = unsafe { libc::getppid() };
    PARENT.get().is_some_and(|parent| *parent != now)
}

/// A gated install on Windows ends only by its release or its limit.
#[cfg(not(unix))]
fn parent_gone() -> bool {
    false
}

/// Ends the installer with `code`, first setting its code file's folder to
/// 0500 when `lock_code_folder` says so (Unix).
fn leave(settings: &Settings, file: &str, code: i32) -> ! {
    #[cfg(unix)]
    if settings.lock_code_folder {
        use std::os::unix::fs::PermissionsExt;
        if let Some(folder) = Path::new(file).parent() {
            let _ = fs::set_permissions(folder, fs::Permissions::from_mode(0o500));
        }
    }
    #[cfg(not(unix))]
    let _ = (settings, file);
    process::exit(code)
}

/// The names of the `00LOCK-*` entries of the library `lib`, sorted and
/// joined by spaces; none when it cannot be read.
fn lock_dirs(lib: &str) -> String {
    let mut names: Vec<String> = fs::read_dir(lib)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(R_LOCK_PREFIX))
        .collect();
    names.sort();
    names.join(" ")
}

/// The package, library, repositories, pid file, index folder and
/// install-once term of an installer's code, with each string's escapes
/// undone. A string the code does not hold is `None`.
fn read_installer(code: &str) -> Option<Installer> {
    let string_after = |key: &str| Some(r_string(after(code, key)?)?.0);
    let repos = if code.contains("r <- getOption(\"repos\")") {
        None
    } else {
        Some(r_strings(after(code, "r <- c(")?)?)
    };
    Some(Installer {
        package: string_after("loadNamespace(\"")?,
        lib: string_after(", lib = \""),
        repos,
        pid_file: string_after("writeLines(as.character(Sys.getpid()), \""),
        index_dir: string_after("list.files(\""),
        once: code.contains(" character(0) else "),
    })
}

/// The text of `code` after the first `key`.
fn after<'a>(code: &'a str, key: &str) -> Option<&'a str> {
    code.find(key).map(|at| &code[at + key.len()..])
}

/// The R strings `"a", "b"` up to the `)` that ends them.
fn r_strings(mut rest: &str) -> Option<Vec<String>> {
    let mut strings = Vec::new();
    while !rest.starts_with(')') {
        let (text, after) = r_string(rest.strip_prefix('"')?)?;
        strings.push(text);
        rest = after.strip_prefix(", ").unwrap_or(after);
    }
    Some(strings)
}

/// The text of an R string whose opening `"` is already read, up to the
/// first `"` that is not escaped, with `\"`, `\\`, `\n` and `\r` undone,
/// and what follows it.
fn r_string(rest: &str) -> Option<(String, &str)> {
    let mut text = String::new();
    let mut chars = rest.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' => match chars.next()?.1 {
                'n' => text.push('\n'),
                'r' => text.push('\r'),
                escaped => text.push(escaped),
            },
            '"' => return Some((text, &rest[at + 1..])),
            c => text.push(c),
        }
    }
    None
}

/// The BiocVersion probe, given the library `lib` after its code, if any.
/// Lines a profile would print come first; then it hangs, or prints as the
/// probe's `cat("\n", <version>, "\n", sep = "")` does, with `biocversion`
/// as the version. With `biocversion_default_only`, BiocVersion is in R's
/// default libraries only, so a probe given a library prints only the two
/// newlines.
fn biocversion(settings: &Settings, lib: Option<&String>) {
    for line in &settings.biocversion_preamble {
        out(&format!("{line}\n"));
    }
    if settings.biocversion_hangs {
        thread::sleep(LONG_HANG);
        return;
    }
    let found = if settings.biocversion_default_only && lib.is_some() {
        ""
    } else {
        settings.biocversion.as_str()
    };
    out(&format!("\n{found}\n"));
}

/// The packages the installer has installed, from `fake-r-installed.txt`.
fn installed() -> Vec<String> {
    fs::read_to_string(sibling(INSTALLED))
        .map(|text| text.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

fn run_app(settings: &Settings, code: &str) {
    let (Some(port), Some(app)) = (launch_port(code), launch_path(code)) else {
        say(&format!(
            "fake Rscript: cannot read the port or path in {code}"
        ));
        process::exit(2);
    };
    log(&format!("run {} {port} {app}", process::id()));
    log(&format!("code {code}"));
    for line in &settings.stderr {
        say(line);
    }
    let lifetime = Duration::from_millis(settings.lifetime_ms);
    thread::spawn(move || {
        thread::sleep(lifetime);
        process::exit(0);
    });

    let mode = env::var("FAKE_R_MODE").unwrap_or_else(|_| settings.mode.clone());
    match mode.as_str() {
        "serve" => serve(port),
        "hang" => loop {
            thread::sleep(HANG);
        },
        "crash" => {
            say("Error in library(foo) : there is no package called 'foo'");
            process::exit(1);
        }
        "exit0" => process::exit(0),
        "signal" => kill_self(),
        "ignore-term" => {
            ignore_term();
            serve(port);
        }
        "child" => {
            start_child();
            serve(port);
        }
        other => {
            say(&format!("fake Rscript: unknown mode {other}"));
            process::exit(2);
        }
    }
}

/// The app path in `shiny::runApp('<path>', port = ...)`, with `\'` and `\"`
/// undone. It ends at the first quote that is not escaped.
fn launch_path(code: &str) -> Option<String> {
    let open = "runApp('";
    let rest = &code[code.find(open)? + open.len()..];
    let mut path = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next()? {
                quote @ ('\'' | '"') => path.push(quote),
                other => {
                    path.push('\\');
                    path.push(other);
                }
            },
            '\'' => return chars.as_str().starts_with(", port").then_some(path),
            c => path.push(c),
        }
    }
    None
}

/// The `N` in `port = N`. The last one counts, as the app path comes first.
fn launch_port(code: &str) -> Option<u16> {
    let key = "port = ";
    let rest = &code[code.rfind(key)? + key.len()..];
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// Binds the port as Shiny does and answers every request with 404.
fn serve(port: u16) -> ! {
    say("Loading required package: shiny");
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => listener,
        Err(err) => {
            say(&format!(
                "Error in startServer(host, port, appHandlers) : Failed to create server: {err}"
            ));
            process::exit(1);
        }
    };
    say(&format!("Listening on http://127.0.0.1:{port}"));
    for stream in listener.incoming().flatten() {
        thread::spawn(move || answer(&stream));
    }
    process::exit(0);
}

fn answer(stream: &TcpStream) {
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
    log(&format!("request {}", request_line.trim_end()));
    let body = "Not Found";
    let response = format!(
        "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = stream;
    let _ = stream.write_all(response.as_bytes());
}

/// Starts a copy of this program that hangs, in this program's process group
/// or Job Object, and logs its pid.
fn start_child() {
    let exe = env::current_exe().expect("the fake's own path");
    let mut command = Command::new(exe);
    command
        .args(env::args_os().skip(1))
        .env("FAKE_R_MODE", "hang");
    spawn_child(command);
}

/// Starts a copy of this program that logs nothing and sleeps
/// ([`sleep_as_child`]), as R starts `R CMD INSTALL`: in this program's
/// process group or Job Object, with its output pipes, and logs its pid.
/// `how` is `sleeps`, or `ignores-term` for one that ignores SIGTERM.
fn start_child_as(how: &str) {
    let exe = env::current_exe().expect("the fake's own path");
    let mut command = Command::new(exe);
    command.args([CHILD_FLAG, how]);
    spawn_child(command);
}

/// A process the installer started: ignores SIGTERM when asked (Unix), as a
/// build stuck in a compiler can, then sleeps until something ends it.
fn sleep_as_child(ignores_term: bool) -> ! {
    if ignores_term {
        ignore_term();
    }
    thread::sleep(LONG_HANG);
    process::exit(0)
}

/// Starts `command` with no console window, logs `child <pid>` and waits
/// for it in a thread of its own.
fn spawn_child(mut command: Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    match command.spawn() {
        Ok(mut child) => {
            log(&format!("child {}", child.id()));
            thread::spawn(move || child.wait());
        }
        Err(err) => {
            say(&format!("fake Rscript: cannot start a child: {err}"));
            process::exit(1);
        }
    }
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
    say("fake Rscript: mode signal needs Unix");
    process::exit(1);
}

fn read_settings() -> Settings {
    let path = sibling("fake-r.json");
    let Ok(text) = fs::read_to_string(&path) else {
        return Settings::default();
    };
    serde_json::from_str(&text).unwrap_or_else(|err| {
        say(&format!(
            "fake Rscript: cannot read {}: {err}",
            path.display()
        ));
        process::exit(3);
    })
}

/// A file next to this program.
fn sibling(name: &str) -> PathBuf {
    env::current_exe()
        .expect("the fake's own path")
        .with_file_name(name)
}

/// Appends a line to `fake-r.log`, in one write so lines from several
/// processes do not mix.
fn log(line: &str) {
    append(&sibling("fake-r.log"), &format!("{line}\n"));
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
