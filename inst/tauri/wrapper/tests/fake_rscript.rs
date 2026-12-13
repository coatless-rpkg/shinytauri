//! The fake `Rscript`'s answers for the installer's code file, the
//! library-aware package check and the BiocVersion probe, its gate, and the
//! folder and environment it logs.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use shinytauri_wrapper::r_launch::{
    InstallerOptions, VERSION_PROBE, biocversion_code, installer_code, missing_packages_code,
};
use tempfile::TempDir;

use common::{Release, fake_r, log_lines, same_folder};

/// A temporary folder holding a fake `Rscript` with these settings.
fn fake(settings: Value) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let rscript = fake_r(dir.path(), settings);
    (dir, rscript)
}

/// Runs `Rscript -e <code>` to the end.
fn run(rscript: &Path, code: &str) -> Output {
    run_args(rscript, &["-e", code])
}

/// Runs `Rscript <args...>` to the end.
fn run_args(rscript: &Path, args: &[&str]) -> Output {
    Command::new(rscript)
        .args(args)
        .output()
        .expect("run the fake")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// No library, repository, pid file or index folder, and the package
/// installed whatever is there.
const BARE: InstallerOptions<'static> = InstallerOptions {
    lib: None,
    repos: &[],
    pid_file: None,
    index_dir: None,
    if_still_missing: false,
};

/// The installer for `rematch` into R's default library.
fn rematch_installer() -> String {
    installer_code("rematch", &BARE)
}

/// Writes `code` to `<dir>/<name>` and runs `Rscript <file>` to the end, as
/// the wrapper runs the installer. Gives the file and how it ran.
fn run_file(rscript: &Path, dir: &Path, name: &str, code: &str) -> (PathBuf, Output) {
    let file = dir.join(name);
    std::fs::write(&file, format!("{code}\n")).expect("write the code file");
    let out = run_args(rscript, &[&file.to_string_lossy()]);
    (file, out)
}

/// Writes the installer for `rematch` into R's default library to
/// `<dir>/install.R`, and gives the file.
fn installer_file(dir: &Path) -> PathBuf {
    let file = dir.join("install.R");
    std::fs::write(&file, format!("{}\n", rematch_installer())).expect("write the code file");
    file
}

/// Waits up to 10 s for the fake in `dir` to log `line`.
fn logs_within(dir: &Path, line: &str) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if log_lines(dir).iter().any(|logged| logged == line) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The fields of each `installer` line in `log`.
fn installers(log: &[String]) -> Vec<Value> {
    log.iter()
        .filter_map(|line| line.strip_prefix("installer "))
        .map(|fields| serde_json::from_str(fields).expect("the installer line as JSON"))
        .collect()
}

#[test]
fn the_fake_installs_and_checks() {
    let (dir, rscript) = fake(json!({"missing": ["rematch"]}));
    let check = missing_packages_code(&["shiny".into(), "rematch".into()]);

    let first = run(&rscript, &check);
    assert!(first.status.success(), "{first:?}");
    assert_eq!(stdout(&first), "rematch");

    let (file, install) = run_file(&rscript, dir.path(), "install.R", &rematch_installer());
    assert!(install.status.success(), "{install:?}");

    let second = run(&rscript, &check);
    assert!(second.status.success(), "{second:?}");
    assert_eq!(stdout(&second), "");

    let log = log_lines(dir.path());
    for line in [
        format!("check {check}"),
        format!("code-file {}", file.display()),
        "install rematch .libPaths()[1L]".to_owned(),
    ] {
        assert!(log.contains(&line), "no {line:?} in {log:?}");
    }
}

/// The installer's library is logged as R reads it, and the check given
/// that library counts what was installed.
#[test]
fn the_fake_reads_the_installers_library() {
    let (dir, rscript) = fake(json!({"missing": ["rematch"]}));
    let lib = r#"/Users/Zoë O'Brien/R libs "2026""#;
    let check = missing_packages_code(&["rematch".into()]);
    let check_args = ["-e", check.as_str(), lib];
    assert_eq!(stdout(&run_args(&rscript, &check_args)), "rematch");

    let code = installer_code(
        "rematch",
        &InstallerOptions {
            lib: Some(lib),
            ..BARE
        },
    );
    let (_file, install) = run_file(&rscript, dir.path(), "install.R", &code);
    assert!(install.status.success(), "{install:?}");
    let log = log_lines(dir.path());
    let line = format!("install rematch {lib}");
    assert!(log.contains(&line), "no {line:?} in {log:?}");
    assert_eq!(installers(&log)[0]["lib"], json!(lib));

    assert_eq!(stdout(&run_args(&rscript, &check_args)), "");
}

#[test]
fn the_fake_prints_the_check_preamble() {
    let (_dir, rscript) = fake(json!({
        "missing": ["a", "b"],
        "check_preamble": ["Welcome to R!", "Hello"],
    }));
    let out = run(&rscript, &missing_packages_code(&["a".into()]));
    assert_eq!(stdout(&out), "Welcome to R!\nHello\na\nb");
}

#[test]
fn the_fake_reports_its_folder_and_environment() {
    let (dir, rscript) = fake(json!({}));
    let work = dir.path().join("work");
    std::fs::create_dir(&work).expect("make the working folder");
    let out = Command::new(&rscript)
        .args(["-e", VERSION_PROBE])
        .current_dir(&work)
        .env("R_PROFILE", "/x/Rprofile")
        .env_remove("R_ENVIRON")
        .env_remove("_R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_")
        .output()
        .expect("run the fake");
    assert!(out.status.success(), "{out:?}");

    let log = log_lines(dir.path());
    let cwd = log
        .iter()
        .find_map(|line| line.strip_prefix("cwd "))
        .unwrap_or_else(|| panic!("no cwd line in {log:?}"));
    assert!(same_folder(cwd, &work), "{cwd} is not {}", work.display());
    let env =
        "env R_PROFILE=/x/Rprofile R_ENVIRON=unset _R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_=unset"
            .to_owned();
    assert!(log.contains(&env), "no {env:?} in {log:?}");
}

/// The probe prints as its code does: a newline, the version if there is
/// one, a newline.
#[test]
fn the_fake_biocversion_modes() {
    let code = biocversion_code();

    let (dir, rscript) = fake(json!({"biocversion": "3.23.1"}));
    let out = run(&rscript, &code);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(stdout(&out), "\n3.23.1\n");
    let line = format!("biocversion {code}");
    let log = log_lines(dir.path());
    assert!(log.contains(&line), "no {line:?} in {log:?}");

    let (_dir, rscript) = fake(json!({}));
    let out = run(&rscript, &code);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(stdout(&out), "\n\n");

    let (_dir, rscript) = fake(json!({"biocversion_hangs": true}));
    let mut child = Command::new(&rscript)
        .args(["-e", &code])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the fake");
    std::thread::sleep(Duration::from_secs(1));
    let ended = child.try_wait().expect("ask whether the fake ended");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(ended, None, "the hanging probe ended");
}

/// The check and the probe get the library as the argument after the
/// code, and the fake logs it on the line after the code.
#[test]
fn the_fake_reads_the_library_argument() {
    let (dir, rscript) = fake(json!({"missing": ["rematch"]}));
    let check = missing_packages_code(&["rematch".into()]);
    let out = run_args(&rscript, &["-e", &check, "/l"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(stdout(&out), "rematch");
    let code = biocversion_code();
    let out = run_args(&rscript, &["-e", &code, "/l"]);
    assert!(out.status.success(), "{out:?}");
    let log = log_lines(dir.path());
    for (name, code) in [("check", &check), ("biocversion", &code)] {
        let at = log
            .iter()
            .position(|line| *line == format!("{name} {code}"))
            .unwrap_or_else(|| panic!("no {name} line in {log:?}"));
        assert_eq!(log.get(at + 1), Some(&format!("{name}-lib /l")), "{log:?}");
    }

    let (dir, rscript) = fake(json!({
        "biocversion": "3.24.0",
        "biocversion_default_only": true
    }));
    let out = run_args(&rscript, &["-e", &code, "/l"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(stdout(&out), "\n\n");
    let out = run(&rscript, &code);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(stdout(&out), "\n3.24.0\n");
    let log = log_lines(dir.path());
    let libs: Vec<&String> = log.iter().filter(|line| line.contains("-lib ")).collect();
    assert_eq!(libs, ["biocversion-lib /l"], "{log:?}");
}

/// The fake reads a code file's installer whole, and writes
/// its pid where the code says, as R would.
#[test]
fn the_fake_parses_the_installer() {
    let (dir, rscript) = fake(json!({}));
    let repos = [
        "https://cloud.r-project.org".to_owned(),
        r#"https://example.org/a"b"#.to_owned(),
    ];
    let lib = r#"/Users/Zoë O'Brien/R lib "2026""#;
    let pid_file = dir.path().join("r.pid");
    let pid_text = pid_file.to_string_lossy();
    let index_dir = dir.path().join("indexes");
    let index_text = index_dir.to_string_lossy();
    let code = installer_code(
        "rematch",
        &InstallerOptions {
            lib: Some(lib),
            repos: &repos,
            pid_file: Some(&pid_text),
            index_dir: Some(&index_text),
            if_still_missing: true,
        },
    );
    let (file, out) = run_file(&rscript, dir.path(), "install-0.R", &code);
    assert!(out.status.success(), "{out:?}");

    let log = log_lines(dir.path());
    let line = format!("code-file {}", file.display());
    assert!(log.contains(&line), "no {line:?} in {log:?}");
    assert_eq!(
        installers(&log),
        [json!({
            "package": "rematch",
            "lib": lib,
            "repos": repos,
            "pid_file": pid_text,
            "index_dir": index_text,
            "once": true,
            "file": file.to_string_lossy(),
        })]
    );
    let pid = log
        .iter()
        .find_map(|line| line.strip_prefix("pid "))
        .unwrap_or_else(|| panic!("no pid line in {log:?}"));
    let written = std::fs::read_to_string(&pid_file).expect("the pid file");
    assert_eq!(written, format!("{pid}\n"));

    let (dir, rscript) = fake(json!({}));
    let (file, out) = run_file(&rscript, dir.path(), "install.R", &rematch_installer());
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        installers(&log_lines(dir.path())),
        [json!({
            "package": "rematch",
            "lib": null,
            "repos": null,
            "pid_file": null,
            "index_dir": null,
            "once": false,
            "file": file.to_string_lossy(),
        })]
    );
}

/// The install-once term skips a package that is installed
/// and not outdated; `brings` installs more; `absent` and `load` fail as
/// the installer's closing checks do.
#[test]
fn the_fake_installs_once() {
    let once = installer_code(
        "rematch",
        &InstallerOptions {
            if_still_missing: true,
            ..BARE
        },
    );
    let (dir, rscript) = fake(json!({"install": "fail"}));
    std::fs::write(dir.path().join("fake-r-installed.txt"), "rematch\n")
        .expect("write fake-r-installed.txt");
    let (_file, out) = run_file(&rscript, dir.path(), "install.R", &once);
    assert!(out.status.success(), "{out:?}");
    let log = log_lines(dir.path());
    assert!(log.contains(&"install-skip rematch".to_owned()), "{log:?}");
    // Outdated, it is installed again, and fails as the settings say.
    let (dir, rscript) = fake(json!({"install": "fail", "outdated": ["rematch"]}));
    std::fs::write(dir.path().join("fake-r-installed.txt"), "rematch\n")
        .expect("write fake-r-installed.txt");
    let (_file, out) = run_file(&rscript, dir.path(), "install.R", &once);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let log = log_lines(dir.path());
    assert!(
        !log.iter().any(|line| line.starts_with("install-skip")),
        "{log:?}"
    );
    // Without the term, an installed package is installed again.
    let (dir, rscript) = fake(json!({"install": "fail"}));
    std::fs::write(dir.path().join("fake-r-installed.txt"), "rematch\n")
        .expect("write fake-r-installed.txt");
    let (_file, out) = run_file(&rscript, dir.path(), "install.R", &rematch_installer());
    assert_eq!(out.status.code(), Some(1), "{out:?}");

    let (dir, rscript) = fake(json!({"missing": ["a", "b"], "brings": {"a": ["b"]}}));
    let code = installer_code("a", &BARE);
    let (_file, out) = run_file(&rscript, dir.path(), "install.R", &code);
    assert!(out.status.success(), "{out:?}");
    let check = run(&rscript, &missing_packages_code(&["a".into(), "b".into()]));
    assert_eq!(stdout(&check), "");

    for (mode, said) in [
        ("absent", "Packages that did not install: rematch\n"),
        (
            "load",
            "Error: package or namespace load failed for 'rematch'\n",
        ),
    ] {
        let (dir, rscript) = fake(json!({"install": mode}));
        let (_file, out) = run_file(&rscript, dir.path(), "install.R", &rematch_installer());
        assert_eq!(out.status.code(), Some(1), "{mode}: {out:?}");
        assert_eq!(stderr(&out), said, "{mode}");
    }
}

#[test]
fn the_fake_installer_modes() {
    let installer = rematch_installer();

    let (dir, rscript) = fake(json!({"install": "fail"}));
    let (_file, out) = run_file(&rscript, dir.path(), "install.R", &installer);
    assert_eq!(out.status.code(), Some(1), "{out:?}");

    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;

        let (dir, rscript) = fake(json!({"install": "signal"}));
        let (_file, out) = run_file(&rscript, dir.path(), "install.R", &installer);
        assert_eq!(out.status.signal(), Some(libc::SIGKILL), "{out:?}");
    }
}

/// A gated install logs `gate <pkg>`, waits for
/// `release-<pkg>` beside the fake, then installs as `ok` does.
#[test]
fn the_fake_gate_waits_for_its_release() {
    let (dir, rscript) = fake(json!({"install": "gate"}));
    let release = Release::new(dir.path(), &["rematch"]);
    let file = installer_file(dir.path());
    let mut child = Command::new(&rscript)
        .arg(&file)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the fake");

    let gated = logs_within(dir.path(), "gate rematch");
    assert!(gated, "{:?}", log_lines(dir.path()));
    std::thread::sleep(Duration::from_millis(200));
    let ended = child.try_wait().expect("ask whether the fake ended");
    assert_eq!(ended, None, "the gate did not wait");
    release.release("rematch");
    let status = child.wait().expect("the fake's end");
    assert!(status.success(), "{status:?}");
    let installed = std::fs::read_to_string(dir.path().join("fake-r-installed.txt"));
    assert_eq!(installed.expect("fake-r-installed.txt"), "rematch\n");
}

/// With no release, the gate exits 1 once
/// `gate_limit_ms` has passed, and on Unix once its parent has gone.
#[test]
fn the_fake_gate_ends_without_its_release() {
    let (dir, rscript) = fake(json!({"install": "gate", "gate_limit_ms": 300}));
    let file = installer_file(dir.path());
    let started = Instant::now();
    let out = run_args(&rscript, &[&file.to_string_lossy()]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(started.elapsed() >= Duration::from_millis(300));
    assert!(log_lines(dir.path()).contains(&"gate rematch".to_owned()));
    assert!(!dir.path().join("fake-r-installed.txt").exists());

    #[cfg(unix)]
    {
        use std::io::{BufRead, BufReader};

        use common::pid_alive;

        let (dir, rscript) = fake(json!({"install": "gate"}));
        let _release = Release::new(dir.path(), &["rematch"]);
        let file = installer_file(dir.path());
        // The shell starts the fake, says its pid, and ends once its input
        // closes, which leaves the fake without its parent.
        let mut sh = Command::new("sh")
            .args(["-c", r#""$0" "$1" >/dev/null 2>&1 & echo $!; read -r line"#])
            .arg(&rscript)
            .arg(&file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start sh");
        let mut said = String::new();
        let stdout = sh.stdout.take().expect("sh's stdout");
        BufReader::new(stdout)
            .read_line(&mut said)
            .expect("the fake's pid");
        let pid: u32 = said.trim().parse().expect("a pid");
        let gated = logs_within(dir.path(), "gate rematch");
        assert!(gated, "{:?}", log_lines(dir.path()));
        assert!(pid_alive(pid));

        drop(sh.stdin.take());
        sh.wait().expect("the shell's end");
        let deadline = Instant::now() + Duration::from_secs(5);
        while pid_alive(pid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!pid_alive(pid), "the fake outlived its parent");
    }
}

#[test]
fn the_fake_installer_prints_its_lines_on_the_named_streams() {
    let installer = rematch_installer();
    let lines = json!(["o1", "e1", "o2"]);

    let (dir, rscript) = fake(json!({"install_lines": lines}));
    let (_file, out) = run_file(&rscript, dir.path(), "install.R", &installer);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        (stdout(&out), stderr(&out)),
        ("o1\no2\n".into(), "e1\n".into())
    );

    for (stream, on_stdout, on_stderr) in [
        ("stdout", "o1\ne1\no2\n", ""),
        ("stderr", "", "o1\ne1\no2\n"),
    ] {
        let (dir, rscript) = fake(json!({
            "install": "fail",
            "install_lines": lines,
            "install_stream": stream,
        }));
        let (_file, out) = run_file(&rscript, dir.path(), "install.R", &installer);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert_eq!(
            (stdout(&out), stderr(&out)),
            (on_stdout.into(), on_stderr.into()),
            "{stream}"
        );
    }
}
