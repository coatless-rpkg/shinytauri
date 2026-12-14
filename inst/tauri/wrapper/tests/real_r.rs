//! The installer's R code, the package check and the BiocVersion probe in a
//! real R: upstream's real-R tests
//! (`a947dca:tests/js/dependency-checker.test.js:298-803`, and
//! `a947dca:tests/js/native-r.test.js:402`), the Bioconductor row and the
//! Windows row.
//!
//! The tests that stand in for a repository run R with the fake profile
//! `tests/fixtures/fake-r-profile.R`, which replaces R's package functions, so
//! the repository address they name is never fetched. The others install from
//! a repository the test serves on 127.0.0.1, or from a `file://` one in its
//! folder. Every library, wrapper home and temporary folder is under the
//! test's own temporary folder.
//!
//! Without `Rscript` on the `PATH` each test skips, saying why, unless
//! `SHINYTAURI_TEST_REAL_R=1`, as CI's crate job sets, makes that a failure.

mod common;

use std::ffi::OsStr;
use std::fs::{self, File, FileTimes};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use shinytauri_wrapper::process::{Cancel, ChildSpec, run_probe};
use shinytauri_wrapper::r_install::{
    InstallError, InstallEvent, InstallRequest, LockLimits, install_packages,
};
use shinytauri_wrapper::r_launch::{
    InstallerOptions, biocversion_code, biocversion_release, installer_code, missing_packages_code,
    parse_missing_names,
};
use tempfile::TempDir;

use common::http::{Server, serve_folder};

/// The R the tests run, found on the `PATH`.
const RSCRIPT: &str = "Rscript";

/// Set to `1`, it makes a missing R a failure rather than a skip.
const REAL_R: &str = "SHINYTAURI_TEST_REAL_R";

/// How long a check or a probe may take.
const LIMIT: Duration = Duration::from_secs(120);

/// How long each package's R may run in an install.
const INSTALL_LIMIT: Duration = Duration::from_secs(600);

/// The `.Platform$pkgType` of an R that installs macOS's ready-made builds, for the fake profile's `FAKE_PKG_TYPE`.
const READY: &str = "mac.binary.big-sur-arm64";

/// The path of the source index in [`local_repo`].
const INDEX: &str = "/src/contrib/PACKAGES";

/// The statement that clears R's install time limit, which `installer_code`
/// writes.
const UNSET_ELAPSED_TIMEOUT: &str = r#"Sys.unsetenv("_R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_"); "#;

/// The real `Rscript`, or `None` after a note on stderr when
/// `Rscript --version` fails; with `SHINYTAURI_TEST_REAL_R=1` that is a
/// panic instead, naming `Rscript`. R is asked once per test binary.
fn rscript() -> Option<ChildSpec> {
    static RUNS: OnceLock<Result<(), String>> = OnceLock::new();
    let runs = RUNS.get_or_init(|| {
        let status = Command::new(RSCRIPT)
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        match status {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(format!("`{RSCRIPT} --version` ended with {status}")),
            Err(err) => Err(format!("`{RSCRIPT} --version` did not start: {err}")),
        }
    });
    match runs {
        Ok(()) => Some(ChildSpec::new(RSCRIPT)),
        Err(reason) if std::env::var_os(REAL_R).is_some_and(|value| value == "1") => {
            panic!("{REAL_R}=1, but {reason}")
        }
        Err(reason) => {
            eprintln!("skipped: needs R ({reason})");
            None
        }
    }
}

/// The fake profile.
fn fake_profile() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("fake-r-profile.R")
}

/// `path` with each `\` turned into `/`, for a path R puts inside code, as
/// upstream's `.replace(/\\/g, '/')`.
fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// The lines of `text` that are not empty, each without its `\r`.
fn lines(text: &str) -> Vec<String> {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The lines of the file `path` that are not empty, or none without it.
fn file_lines(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .map(|text| lines(&text))
        .unwrap_or_default()
}

/// Runs `code` in the real R with the fake profile, from a file as the
/// installer does: the code in `<dir>/install-code.R`, run as
/// `Rscript <file>` with `R_PROFILE_USER` the fixture and `FAKE_LOG` a
/// fresh `<dir>/install-calls.txt`, then `env`, which comes last and so can
/// replace either. Gives R's exit code, the `install.packages()` calls the
/// profile logged, and R's stderr followed by its stdout.
fn run_with_fake_r(
    dir: &Path,
    code: &str,
    env: &[(&str, &str)],
) -> (Option<i32>, Vec<String>, String) {
    let log = dir.join("install-calls.txt");
    match fs::remove_file(&log) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("remove {}: {err}", log.display()),
    }
    let file = dir.join("install-code.R");
    fs::write(&file, code).expect("write the code");
    let mut command = Command::new(RSCRIPT);
    command
        .arg(&file)
        .stdin(Stdio::null())
        .env("R_PROFILE_USER", fake_profile())
        .env("FAKE_LOG", slashed(&log));
    for (name, value) in env {
        command.env(name, value);
    }
    let out = command.output().expect("run Rscript");
    let output = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    (out.status.code(), file_lines(&log), output)
}

/// One run of the real `Rscript` with the user's own R set-up.
struct RRun {
    code: Option<i32>,
    stdout: String,
    /// stderr, then stdout.
    output: String,
}

/// Runs the real `Rscript` with `args`, as upstream's `spawnSync('Rscript',
/// args)`.
fn run_r<S: AsRef<OsStr>>(args: impl IntoIterator<Item = S>) -> RRun {
    let out = Command::new(RSCRIPT)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("run Rscript");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let output = format!("{}{stdout}", String::from_utf8_lossy(&out.stderr));
    RRun {
        code: out.status.code(),
        stdout,
        output,
    }
}

/// [`run_r`]'s stdout, after a panic unless R ended with code 0, as
/// upstream's `execFileSync`.
fn r_stdout<S: AsRef<OsStr>>(args: impl IntoIterator<Item = S>) -> String {
    let run = run_r(args);
    assert_eq!(run.code, Some(0), "{}", run.output);
    run.stdout
}

/// A temporary folder for a test with an empty library `lib` in it, as
/// upstream's `withTempDir` and `fs.mkdirSync(lib)`, and the library's
/// path.
fn with_lib() -> (TempDir, String) {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let lib = dir.path().join("lib");
    fs::create_dir(&lib).expect("a library");
    let lib = lib.to_str().expect("a UTF-8 path").to_owned();
    (dir, lib)
}

/// The repositories of upstream's real-R tests, which only the
/// fake profile reads: it never fetches them.
fn cran() -> Vec<String> {
    vec!["https://cloud.r-project.org".to_owned()]
}

/// The installer's options for a library and repositories, with the other
/// three off: upstream's `rInstallCode(pkg, repos, lib)`.
fn plain<'a>(lib: Option<&'a str>, repos: &'a [String]) -> InstallerOptions<'a> {
    InstallerOptions {
        lib,
        repos,
        pid_file: None,
        index_dir: None,
        if_still_missing: false,
    }
}

/// The real R's own path for `lib`, as it writes it: upstream's
/// `normalizePath(commandArgs(TRUE)[1], winslash = "/")`, so the short and
/// long forms of a Windows path agree.
fn r_normalized(lib: &str) -> String {
    let code = r#"cat(normalizePath(commandArgs(TRUE)[1], winslash = "/"))"#;
    r_stdout(["-e", code, lib])
}

/// What the package check finds missing of `packages` in `lib`, run as the
/// backend runs it: `Rscript -e <code> <lib>`.
async fn check(r: &ChildSpec, packages: &[&str], lib: &Path) -> Vec<String> {
    let packages: Vec<String> = packages.iter().map(|name| (*name).to_owned()).collect();
    let spec = r
        .clone()
        .arg("-e")
        .arg(missing_packages_code(&packages))
        .arg(lib);
    let run = run_probe(&spec, Some(LIMIT), &Cancel::never()).await;
    assert!(run.succeeded(), "the check: {run:?}");
    parse_missing_names(&run.stdout, &packages)
}

/// The Bioconductor release the BiocVersion probe reads in `lib`, run as
/// the backend runs it: `Rscript -e <code> <lib>`.
async fn probe(r: &ChildSpec, lib: &Path) -> Option<String> {
    let spec = r.clone().arg("-e").arg(biocversion_code()).arg(lib);
    let run = run_probe(&spec, Some(LIMIT), &Cancel::never()).await;
    assert!(run.succeeded(), "the probe: {run:?}");
    biocversion_release(&run.stdout)
}

/// Writes a BiocVersion 3.22.0 into `lib` as `packageVersion()` finds it.
fn biocversion_in(lib: &Path) {
    let package = lib.join("BiocVersion");
    fs::create_dir_all(&package).expect("BiocVersion's folder");
    fs::write(
        package.join("DESCRIPTION"),
        "Package: BiocVersion\nVersion: 3.22.0\nTitle: x\nDescription: x\nLicense: x\n",
    )
    .expect("BiocVersion's DESCRIPTION");
}

/// A repository on 127.0.0.1 of two small source packages, `pkga`, which
/// imports `pkgb`, and `pkgb`, for installs by the real R. It
/// has no ready-made builds, so R installs the sources. Its folder also
/// holds `tmp/`, the installs' temporary folder, as upstream points
/// `os.tmpdir()` there.
struct LocalRepo {
    dir: TempDir,
    server: Server,
    /// `http://127.0.0.1:<port>`, with no `/` at the end.
    url: String,
}

impl LocalRepo {
    /// The installs' temporary folder.
    fn temp(&self) -> PathBuf {
        self.dir.path().join("tmp")
    }

    /// The path of each request so far, in order.
    fn paths(&self) -> Vec<String> {
        self.server
            .requests()
            .iter()
            .filter_map(|head| head.split_whitespace().nth(1))
            .map(str::to_owned)
            .collect()
    }

    /// How many times R has downloaded the source index.
    fn index_downloads(&self) -> usize {
        self.paths().iter().filter(|path| *path == INDEX).count()
    }

    /// An install of `packages` into `lib` by `r` from this repository
    /// alone, with the wrapper home and the temporary folder in the
    /// repository's folder.
    fn request(&self, r: &ChildSpec, packages: &[&str], lib: &Path) -> InstallRequest {
        InstallRequest {
            r: r.clone(),
            packages: packages.iter().map(|name| (*name).to_owned()).collect(),
            lib: Some(lib.to_path_buf()),
            repos: vec![self.url.clone()],
            home: self.dir.path().join("home"),
            temp: self.temp(),
            limit: INSTALL_LIMIT,
            lock: LockLimits::default(),
        }
    }
}

/// Makes and serves the repository of [`LocalRepo`].
fn local_repo() -> LocalRepo {
    let dir = tempfile::tempdir().expect("a temporary folder");
    fs::create_dir(dir.path().join("tmp")).expect("the installs' temporary folder");
    let contrib = dir.path().join("repo").join("src").join("contrib");
    fs::create_dir_all(&contrib).expect("the repository's folder");
    let build = dir.path().join("build");
    let mut index = Vec::new();
    for (name, imports) in [("pkga", Some("pkgb")), ("pkgb", None)] {
        let package = build.join(name);
        fs::create_dir_all(package.join("R")).expect("the package's folder");
        let mut fields = vec![format!("Package: {name}"), "Version: 1.0".to_owned()];
        fields.extend(imports.map(|imports| format!("Imports: {imports}")));
        fields.push("NeedsCompilation: no".to_owned());
        let rest = [
            "Title: A Test Package",
            "Description: A package for tests.",
            "Author: Test",
            "Maintainer: Test <test@example.org>",
            "License: MIT",
        ];
        let description = format!("{}\n{}\n", fields.join("\n"), rest.join("\n"));
        fs::write(package.join("DESCRIPTION"), description).expect("the DESCRIPTION");
        let namespace = match imports {
            Some(imports) => format!("export({name})\nimportFrom({imports}, {imports})\n"),
            None => format!("export({name})\n"),
        };
        fs::write(package.join("NAMESPACE"), namespace).expect("the NAMESPACE");
        fs::write(
            package.join("R").join(format!("{name}.R")),
            format!("{name} <- function() \"{name}\"\n"),
        )
        .expect("the package's code");
        index.push(fields.join("\n"));
    }
    let tar = concat!(
        "a <- commandArgs(TRUE); setwd(a[1]); for (p in c(\"pkga\", \"pkgb\")) ",
        "utils::tar(file.path(a[2], paste0(p, \"_1.0.tar.gz\")), p, compression = \"gzip\", tar = \"internal\")",
    );
    r_stdout([
        OsStr::new("-e"),
        OsStr::new(tar),
        build.as_os_str(),
        contrib.as_os_str(),
    ]);
    fs::write(
        contrib.join("PACKAGES"),
        format!("{}\n", index.join("\n\n")),
    )
    .expect("the repository's index");
    let server = serve_folder(&dir.path().join("repo"));
    let url = server.url("");
    LocalRepo { dir, server, url }
}

/// Installs `request` with no cancel, as upstream's `installR()`, and
/// gives how it ended and the package of each `Installing` event.
async fn install(request: InstallRequest) -> (Result<(), InstallError>, Vec<String>) {
    let mut installing = Vec::new();
    let result = install_packages(request, Cancel::never(), |event| {
        if let InstallEvent::Installing { package, .. } = event {
            installing.push(package);
        }
        true
    })
    .await;
    (result, installing)
}

/// In an R that installs ready-made builds, those come first in one
/// call, and the source-only package reached through them is installed too.
#[test]
fn real_r_installs_the_tree_ready_made_first() {
    if rscript().is_none() {
        return;
    }
    let (dir, lib) = with_lib();
    let repos = cran();
    let code = installer_code("topA", &plain(Some(lib.as_str()), &repos));
    let (status, calls, output) = run_with_fake_r(dir.path(), &code, &[("FAKE_PKG_TYPE", READY)]);
    assert_eq!(calls, ["binary readyB,topA", "source srcOnlyC"], "{output}");
    assert_eq!(status, Some(0), "{output}");
}

/// An R that only builds from source, as Homebrew's, gets every
/// package with R's default type.
#[test]
fn real_r_builds_from_source_where_r_only_builds_from_source() {
    if rscript().is_none() {
        return;
    }
    let dir = tempfile::tempdir().expect("a temporary folder");
    let repos = cran();
    let code = installer_code("topA", &plain(None, &repos));
    let (status, calls, output) =
        run_with_fake_r(dir.path(), &code, &[("FAKE_PKG_TYPE", "source")]);
    assert_eq!(
        calls,
        ["default srcOnlyC", "default readyB", "default topA"],
        "{output}"
    );
    assert_eq!(status, Some(0), "{output}");
}

/// A package that is still missing fails the install with R's
/// message.
#[test]
fn real_r_fails_when_a_package_is_still_missing() {
    if rscript().is_none() {
        return;
    }
    let (dir, lib) = with_lib();
    let repos = cran();
    let code = installer_code("topA", &plain(Some(lib.as_str()), &repos));
    for pkg_type in [READY, "source"] {
        let env = [("FAKE_PKG_TYPE", pkg_type), ("FAKE_SKIP", "srcOnlyC")];
        let (status, _, output) = run_with_fake_r(dir.path(), &code, &env);
        assert_eq!(status, Some(1), "{pkg_type}: {output}");
        assert!(
            output.contains("there is no package called 'srcOnlyC'"),
            "{pkg_type}: {output}"
        );
    }
}

/// The install names the packages that did not install.
#[test]
fn real_r_names_the_packages_that_did_not_install() {
    if rscript().is_none() {
        return;
    }
    let (dir, lib) = with_lib();
    let repos = cran();
    let code = installer_code("topA", &plain(Some(lib.as_str()), &repos));
    for pkg_type in [READY, "source"] {
        let env = [("FAKE_PKG_TYPE", pkg_type), ("FAKE_SKIP", "srcOnlyC")];
        let (status, _, output) = run_with_fake_r(dir.path(), &code, &env);
        assert_eq!(status, Some(1), "{pkg_type}: {output}");
        let named = lines(&output).iter().any(|line| {
            line.split_once("Packages that did not install: ")
                .is_some_and(|(_, names)| names.contains("srcOnlyC"))
        });
        assert!(named, "{pkg_type}: {output}");
    }
}

/// An installed dependency older than a package requires is
/// updated.
#[test]
fn real_r_updates_an_outdated_dependency() {
    if rscript().is_none() {
        return;
    }
    let (dir, lib) = with_lib();
    let repos = cran();
    let code = installer_code("topX", &plain(Some(lib.as_str()), &repos));
    let (status, calls, output) = run_with_fake_r(
        dir.path(),
        &code,
        &[("FAKE_WORLD", "outdated"), ("FAKE_PKG_TYPE", READY)],
    );
    assert_eq!(calls, ["binary topX", "source oldDep"], "{output}");
    assert_eq!(status, Some(0), "{output}");
    let (status, calls, output) = run_with_fake_r(
        dir.path(),
        &code,
        &[("FAKE_WORLD", "outdated"), ("FAKE_PKG_TYPE", "source")],
    );
    assert_eq!(calls, ["default oldDep", "default topX"], "{output}");
    assert_eq!(status, Some(0), "{output}");
}

/// The first package of an install is installed even when it is
/// there, a later one that is there is only checked, and a later one that
/// is missing is installed as the first one is.
#[test]
fn real_r_installs_a_present_package_only_when_not_told_it_may_be_there() {
    if rscript().is_none() {
        return;
    }
    let (dir, lib) = with_lib();
    let repos = cran();
    let first = plain(Some(lib.as_str()), &repos);
    let later = InstallerOptions {
        if_still_missing: true,
        ..first
    };
    for pkg_type in [READY, "source"] {
        let env = [("FAKE_WORLD", "outdated"), ("FAKE_PKG_TYPE", pkg_type)];
        let run = |package: &str, options: &InstallerOptions<'_>| {
            run_with_fake_r(dir.path(), &installer_code(package, options), &env)
        };
        let (status, calls, output) = run("oldDep", &first);
        assert_eq!(calls.len(), 1, "{pkg_type}: {output}");
        assert_eq!(status, Some(0), "{pkg_type}: {output}");
        let (status, calls, output) = run("oldDep", &later);
        assert_eq!(calls, Vec::<String>::new(), "{pkg_type}: {output}");
        assert_eq!(status, Some(0), "{pkg_type}: {output}");
        let (status, missing, output) = run("topX", &later);
        let (_, as_first, _) = run("topX", &first);
        assert_eq!(status, Some(0), "{pkg_type}: {output}");
        assert_eq!(missing, as_first, "{pkg_type}: {output}");
        assert_eq!(missing.len(), 2, "{pkg_type}: {output}");
    }
}

/// A dependency that is still too old fails the install with R's
/// message.
#[test]
fn real_r_fails_when_a_dependency_is_still_too_old() {
    if rscript().is_none() {
        return;
    }
    let (dir, lib) = with_lib();
    let repos = cran();
    let code = installer_code("topX", &plain(Some(lib.as_str()), &repos));
    let env = [
        ("FAKE_WORLD", "outdated"),
        ("FAKE_PKG_TYPE", READY),
        ("FAKE_SKIP", "oldDep"),
    ];
    let (status, _, output) = run_with_fake_r(dir.path(), &code, &env);
    assert_eq!(status, Some(1), "{output}");
    assert!(
        output.contains("namespace 'oldDep' 1.0 is being loaded, but >= 2.0 is required"),
        "{output}"
    );
}

/// The package comes after the source packages it reaches through
/// ready-made builds.
#[test]
fn real_r_orders_source_packages_reached_through_builds() {
    if rscript().is_none() {
        return;
    }
    let (dir, lib) = with_lib();
    let repos = cran();
    let code = installer_code("topS", &plain(Some(lib.as_str()), &repos));
    let (status, calls, output) = run_with_fake_r(
        dir.path(),
        &code,
        &[("FAKE_WORLD", "sourcefirst"), ("FAKE_PKG_TYPE", READY)],
    );
    assert_eq!(
        calls,
        ["binary readyB", "source srcOnlyC", "source topS"],
        "{output}"
    );
    assert_eq!(status, Some(0), "{output}");
}

/// Each source package comes after everything it reaches, through
/// any package.
#[test]
fn real_r_orders_each_source_package_after_what_it_reaches() {
    if rscript().is_none() {
        return;
    }
    let (dir, lib) = with_lib();
    let repos = cran();
    let code = installer_code("topS", &plain(Some(lib.as_str()), &repos));
    let (status, calls, output) = run_with_fake_r(
        dir.path(),
        &code,
        &[("FAKE_WORLD", "sourcechain"), ("FAKE_PKG_TYPE", READY)],
    );
    assert_eq!(
        calls,
        [
            "binary readyB",
            "source srcOnlyD",
            "source srcOnlyC",
            "source topS"
        ],
        "{output}"
    );
    assert_eq!(status, Some(0), "{output}");
}

/// A package without compiled code whose source is newer than its
/// ready-made build is installed from source; one with compiled code keeps
/// its build.
#[test]
fn real_r_takes_a_newer_source_without_compiled_code() {
    if rscript().is_none() {
        return;
    }
    let (dir, lib) = with_lib();
    let repos = cran();
    let code = installer_code("topN", &plain(Some(lib.as_str()), &repos));
    let (status, calls, output) = run_with_fake_r(
        dir.path(),
        &code,
        &[("FAKE_WORLD", "newer"), ("FAKE_PKG_TYPE", READY)],
    );
    assert_eq!(calls, ["binary compC,topN", "source pureP"], "{output}");
    assert_eq!(status, Some(0), "{output}");
}

/// A package with compiled code and no ready-made build goes to
/// `type = "both"`.
#[test]
fn real_r_leaves_compiled_code_to_type_both() {
    if rscript().is_none() {
        return;
    }
    let (dir, lib) = with_lib();
    let repos = cran();
    let code = installer_code("topZ", &plain(Some(lib.as_str()), &repos));
    let (status, calls, output) = run_with_fake_r(
        dir.path(),
        &code,
        &[("FAKE_WORLD", "compiledsource"), ("FAKE_PKG_TYPE", READY)],
    );
    assert_eq!(
        calls,
        ["binary topZ", "both compS", "source pureS"],
        "{output}"
    );
    assert_eq!(status, Some(0), "{output}");
}

/// The R code that makes, in the folder it is given, a repository whose
/// package pureP, without compiled code, has a ready-made build of 1.0 and
/// a source of 1.1, for this R. It stops with status 3 in an R
/// that installs only from source, and with status 4 when it cannot make
/// the ready-made build, as on Windows without a zip program.
const NEWER_SOURCE_REPO: &str = r#"
dir <- commandArgs(TRUE)[1]
if (.Platform$pkgType == "source") quit(status = 3)
make <- function(version) {
  pkg <- file.path(dir, paste0("build-", version), "pureP")
  dir.create(file.path(pkg, "R"), recursive = TRUE)
  writeLines(c("Package: pureP", paste("Version:", version), "Title: A Test Package",
               "Description: A package for tests.", "Author: Test",
               "Maintainer: Test <test@example.org>", "License: MIT", "NeedsCompilation: no"),
             file.path(pkg, "DESCRIPTION"))
  writeLines("export(pureP)", file.path(pkg, "NAMESPACE"))
  writeLines(sprintf("pureP <- function() \"%s\"", version), file.path(pkg, "R", "pureP.R"))
  pkg
}
src <- file.path(dir, "repo", "src", "contrib")
bin <- file.path(dir, "repo", substring(contrib.url("", "binary"), 2))
dir.create(src, recursive = TRUE)
dir.create(bin, recursive = TRUE)
setwd(dirname(make("1.1")))
utils::tar(file.path(src, "pureP_1.1.tar.gz"), "pureP", compression = "gzip", tar = "internal")
tools::write_PACKAGES(src, type = "source")
lib <- file.path(dir, "build-lib")
dir.create(lib)
install.packages(make("1.0"), lib = lib, repos = NULL, type = "source", quiet = TRUE)
setwd(lib)
made <- if (startsWith(.Platform$pkgType, "mac.binary")) {
  utils::tar(file.path(bin, "pureP_1.0.tgz"), "pureP", compression = "gzip", tar = "internal") == 0 &&
    tools::write_PACKAGES(bin, type = "mac.binary") > 0
} else {
  suppressWarnings(utils::zip(file.path(bin, "pureP_1.0.zip"), "pureP")) == 0 &&
    tools::write_PACKAGES(bin, type = "win.binary") > 0
}
if (!isTRUE(made)) quit(status = 4)
"#;

/// In a real R and a real (`file://`) repository, the newer source
/// of a package without compiled code is installed, not its older build.
#[test]
fn real_r_takes_the_newer_source_in_a_real_repository() {
    if rscript().is_none() {
        return;
    }
    let dir = tempfile::tempdir().expect("a temporary folder");
    let maker = dir.path().join("make-repo.R");
    fs::write(&maker, NEWER_SOURCE_REPO).expect("write the repository's maker");
    let made = run_r([maker.as_os_str(), dir.path().as_os_str()]);
    let skip = match made.code {
        Some(3) => Some("this R installs only from source"),
        Some(4) => Some("cannot make a ready-made build here"),
        _ => None,
    };
    if let Some(reason) = skip {
        eprintln!("skipped: {reason}");
        return;
    }
    assert_eq!(made.code, Some(0), "{}", made.output);
    let repo = slashed(&dir.path().join("repo"));
    let url = if repo.starts_with('/') {
        format!("file://{repo}")
    } else {
        format!("file:///{repo}")
    };
    let lib = dir.path().join("lib");
    fs::create_dir(&lib).expect("a library");
    let file = dir.path().join("install.R");
    let repos = [url];
    let code = installer_code("pureP", &plain(lib.to_str(), &repos));
    fs::write(&file, code).expect("write the code");

    let run = run_r([&file]);

    assert_eq!(run.code, Some(0), "{}", run.output);
    let description = fs::read_to_string(lib.join("pureP").join("DESCRIPTION"))
        .unwrap_or_else(|err| panic!("pureP's DESCRIPTION ({err}): {}", run.output));
    assert!(
        lines(&description)
            .iter()
            .any(|line| line == "Version: 1.1"),
        "{}",
        run.output
    );
}

/// A base package is never installed, and one that is too old fails
/// the install with R's message.
#[test]
fn real_r_never_installs_a_base_package() {
    if rscript().is_none() {
        return;
    }
    let (dir, lib) = with_lib();
    let repos = cran();
    let code = installer_code("topB", &plain(Some(lib.as_str()), &repos));
    for pkg_type in [READY, "source"] {
        let env = [("FAKE_WORLD", "basereq"), ("FAKE_PKG_TYPE", pkg_type)];
        let (status, calls, output) = run_with_fake_r(dir.path(), &code, &env);
        let methods = calls.iter().any(|call| {
            call.split(' ')
                .nth(1)
                .is_some_and(|packages| packages.split(',').any(|name| name == "methods"))
        });
        assert!(!methods, "{pkg_type}: {calls:?}");
        assert_eq!(status, Some(1), "{pkg_type}: {output}");
        assert!(
            output.contains("namespace 'methods' 4.6.0 is being loaded, but >= 99.0 is required"),
            "{pkg_type}: {output}"
        );
    }
}

/// The target library comes first in the R processes the install
/// starts, after the user's profile, which the installer and each of them
/// read.
#[test]
fn real_r_puts_the_library_first_in_rs_install_processes() {
    if rscript().is_none() {
        return;
    }
    let (dir, lib) = with_lib();
    let repos = cran();
    let seen = slashed(&dir.path().join("seen.txt"));
    let ran = dir.path().join("profile-ran.txt");
    let ran_text = ran.to_str().expect("a UTF-8 path");
    let code = installer_code("topA", &plain(Some(lib.as_str()), &repos));
    let env = [("FAKE_SEEN", seen.as_str()), ("FAKE_PROFILE_RAN", ran_text)];
    let (_, calls, output) = run_with_fake_r(dir.path(), &code, &env);
    let expected = r_normalized(&lib);
    let seen = file_lines(Path::new(&seen));
    assert_eq!(
        seen.first(),
        Some(&expected),
        "library path was: {}",
        seen.join(", ")
    );
    assert_eq!(file_lines(&ran).len(), 1 + calls.len(), "{output}");
}

/// The target library comes first in R's install processes when
/// the user's profile fails there, and the profile's error is shown.
#[test]
fn real_r_puts_the_library_first_when_the_profile_fails() {
    if rscript().is_none() {
        return;
    }
    let (dir, lib) = with_lib();
    let repos = cran();
    let seen_file = dir.path().join("seen.txt");
    let seen = slashed(&seen_file);
    let code = installer_code("topA", &plain(Some(lib.as_str()), &repos));
    let env = [("FAKE_SEEN", seen.as_str()), ("FAKE_PROFILE_FAILS", "1")];
    let (_, _, output) = run_with_fake_r(dir.path(), &code, &env);
    let expected = r_normalized(&lib);
    assert!(
        seen_file.is_file(),
        "R's install process did not start: {output}"
    );
    let seen = file_lines(&seen_file);
    assert_eq!(
        seen.first(),
        Some(&expected),
        "library path was: {}",
        seen.join(", ")
    );
    assert!(output.contains("this profile is broken"), "{output}");
}

/// The package check reads a library whose path holds a backslash,
/// which R's front end on macOS and Linux would halve in `-e` code.
#[cfg(unix)]
#[tokio::test]
async fn the_check_reads_a_library_whose_path_holds_a_backslash() {
    let Some(r) = rscript() else { return };
    let dir = tempfile::tempdir().expect("a temporary folder");
    let lib = dir.path().join(r"a\b");
    // A package as installed.packages() finds it: by its metadata.
    let present = concat!(
        r#"d <- file.path(commandArgs(TRUE)[1], "present", "Meta"); dir.create(d, recursive = TRUE); "#,
        r#"saveRDS(list(DESCRIPTION = c(Package = "present", Version = "1.0")), file.path(d, "package.rds"))"#,
    );
    r_stdout([OsStr::new("-e"), OsStr::new(present), lib.as_os_str()]);
    assert_eq!(check(&r, &["present", "absent"], &lib).await, ["absent"]);
}

/// The BiocVersion probe reads a library whose path holds a
/// backslash.
#[cfg(unix)]
#[tokio::test]
async fn real_r_probe_reads_a_library_whose_path_holds_a_backslash() {
    let Some(r) = rscript() else { return };
    let dir = tempfile::tempdir().expect("a temporary folder");
    let lib = dir.path().join(r"a\b");
    biocversion_in(&lib);
    assert_eq!(probe(&r, &lib).await.as_deref(), Some("3.22"));
}

/// R records its process id in the file it is given, whose name
/// holds an apostrophe and spaces, and a backslash except on Windows.
#[test]
fn real_r_records_its_pid() {
    if rscript().is_none() {
        return;
    }
    let (dir, lib) = with_lib();
    let repos = cran();
    let name = if cfg!(windows) {
        "it's here.r-pid"
    } else {
        r"it's \ here.r-pid"
    };
    let pid_file = dir.path().join(name);
    let options = InstallerOptions {
        pid_file: pid_file.to_str(),
        ..plain(Some(lib.as_str()), &repos)
    };
    let (status, _, output) = run_with_fake_r(dir.path(), &installer_code("topA", &options), &[]);
    assert_eq!(status, Some(0), "{output}");
    let text = fs::read_to_string(&pid_file).expect("the pid file");
    let pid: u32 = text
        .trim()
        .parse()
        .unwrap_or_else(|err| panic!("{text:?}: {err}"));
    assert!(pid > 0 && pid != std::process::id(), "{pid}");
}

/// Backslashes and quotes in repository addresses and in the
/// library reach R intact, and none ends a string.
#[test]
fn real_r_keeps_backslashes_and_quotes_in_addresses() {
    if rscript().is_none() {
        return;
    }
    let addresses = [
        r"file:///C:\repo\",
        r#"https://example.org/a"b"#,
        r#"https://x.example/"); system("echo pwned"#,
    ]
    .map(str::to_owned);
    let lib = r"C:\Users\me\R lib\";
    let dir = tempfile::tempdir().expect("a temporary folder");
    let code = dir.path().join("install-code.R");
    fs::write(
        &code,
        installer_code("airway", &plain(Some(lib), &addresses)),
    )
    .expect("write the code");
    let reader = dir.path().join("read-code.R");
    let read_code = [
        "exprs <- parse(file = commandArgs(TRUE)[1])",
        "calls <- unlist(lapply(exprs, function(e) all.names(e)))",
        r#"if ("system" %in% calls) stop("the code calls system()")"#,
        r#"for (e in exprs) if (is.call(e) && identical(e[[1]], as.name("<-")) && identical(e[[2]], as.name("r"))) writeLines(eval(e[[3]]))"#,
        r#"for (e in exprs) if (is.call(e) && identical(e[[1]], as.name("<-")) && identical(e[[2]], as.name("libs"))) writeLines(eval(e[[3]][[2]]))"#,
        "",
    ];
    fs::write(&reader, read_code.join("\n")).expect("write the reader");
    let read = r_stdout([&reader, &code]);
    let mut expected = addresses.to_vec();
    expected.push(lib.to_owned());
    assert_eq!(lines(&read), expected);
}

/// The code of every one of the 32 combinations of
/// `installer_code`'s options parses.
#[test]
fn every_option_combination_parses() {
    if rscript().is_none() {
        return;
    }
    let dir = tempfile::tempdir().expect("a temporary folder");
    let repos = cran();
    let none: &[String] = &[];
    let mut files = Vec::new();
    for set in 0..32_u8 {
        let on = |bit: u8| set & (1 << bit) != 0;
        let options = InstallerOptions {
            lib: on(0).then_some("/tmp/my lib"),
            repos: if on(1) { repos.as_slice() } else { none },
            pid_file: on(2).then_some(r#"/tmp/it's \ "here".r-pid"#),
            index_dir: on(3).then_some(r"C:\Users\me\indexes\"),
            if_still_missing: on(4),
        };
        let name = format!(
            "lib-{}-repos-{}-pid-{}-index-{}-once-{}.R",
            u8::from(on(0)),
            u8::from(on(1)),
            u8::from(on(2)),
            u8::from(on(3)),
            u8::from(on(4)),
        );
        let file = dir.path().join(name);
        fs::write(&file, installer_code("airway", &options)).expect("write the code");
        files.push(file);
    }
    // The code goes to R as files: on Windows, Rscript passes its
    // arguments on through cmd.exe, which ends code at a line break.
    let reader = dir.path().join("parse-all.R");
    fs::write(
        &reader,
        "for (f in commandArgs(TRUE)) invisible(parse(file = f))\n",
    )
    .expect("write the reader");
    let run = run_r(std::iter::once(&reader).chain(&files));
    assert_eq!(run.code, Some(0), "{}", run.output);
}

/// An install reaches a library whose path holds a backslash.
#[cfg(unix)]
#[tokio::test]
async fn install_packages_installs_into_a_library_whose_path_holds_a_backslash() {
    let Some(r) = rscript() else { return };
    let repo = local_repo();
    let lib = repo.dir.path().join(r"a\b");
    let (result, _) = install(repo.request(&r, &["pkgb"], &lib)).await;
    assert_eq!(result, Ok(()));
    assert!(lib.join("pkgb").join("DESCRIPTION").is_file());
}

/// The R process of each package reuses the repository index an
/// earlier one read, and the folder that held it between them is gone.
#[tokio::test]
async fn the_r_processes_share_the_repository_indexes() {
    let Some(r) = rscript() else { return };
    let repo = local_repo();
    let lib = repo.dir.path().join("lib");
    let (result, _) = install(repo.request(&r, &["pkga", "pkgb"], &lib)).await;
    assert_eq!(result, Ok(()));
    // Two R processes, one per package, and one download of the index.
    assert_eq!(repo.index_downloads(), 1, "{:?}", repo.paths());
    let left: Vec<PathBuf> = fs::read_dir(repo.temp())
        .expect("the installs' temporary folder")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    assert_eq!(left, Vec::<PathBuf>::new());
}

/// A package an earlier package of the same install brought in is
/// installed once.
#[tokio::test]
async fn a_package_brought_in_earlier_is_installed_once() {
    let Some(r) = rscript() else { return };
    let repo = local_repo();
    let lib = repo.dir.path().join("lib");
    // In alphabetical order, as the backend passes the missing packages:
    // pkga brings in pkgb, which it imports.
    let (result, installing) = install(repo.request(&r, &["pkga", "pkgb"], &lib)).await;
    assert_eq!(result, Ok(()));
    assert_eq!(installing, ["pkga", "pkgb"]);
    let archives: Vec<String> = repo
        .paths()
        .into_iter()
        .filter(|path| path.ends_with(".tar.gz"))
        .collect();
    assert_eq!(
        archives,
        [
            "/src/contrib/pkgb_1.0.tar.gz",
            "/src/contrib/pkga_1.0.tar.gz"
        ]
    );
    assert!(lib.join("pkgb").join("DESCRIPTION").is_file());
}

/// R downloads again an index from the shared folder that is over an hour old,
/// as it does with its own. The index's time is set back, as upstream's
/// `utimesSync` does, since the hour is R's.
#[test]
fn an_index_over_an_hour_old_is_downloaded_again() {
    if rscript().is_none() {
        return;
    }
    let repo = local_repo();
    let index_dir = repo.dir.path().join("indexes");
    fs::create_dir(&index_dir).expect("the index folder");
    let index_text = index_dir.to_str().expect("a UTF-8 path");
    let repos = [repo.url.clone()];
    // Installs pkgb into a new library with the real R, as the installer
    // runs the code.
    let install = |name: &str| {
        let lib = repo.dir.path().join(name);
        fs::create_dir(&lib).expect("a library");
        let options = InstallerOptions {
            index_dir: Some(index_text),
            ..plain(lib.to_str(), &repos)
        };
        let file = repo.dir.path().join(format!("{name}.R"));
        fs::write(&file, installer_code("pkgb", &options)).expect("write the code");
        let run = run_r([&file]);
        assert_eq!(run.code, Some(0), "{name}: {}", run.output);
    };

    install("lib1");
    assert_eq!(repo.index_downloads(), 1, "{:?}", repo.paths());
    let kept: Vec<String> = fs::read_dir(&index_dir)
        .expect("the index folder")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert!(
        kept.iter()
            .any(|name| name.starts_with("repos_") && name.ends_with(".rds")),
        "{kept:?}"
    );
    // An index R read less than an hour ago is read from the folder.
    install("lib2");
    assert_eq!(repo.index_downloads(), 1, "{:?}", repo.paths());
    // One read longer ago is downloaded again.
    let then = SystemTime::now() - Duration::from_secs(2 * 60 * 60);
    for entry in fs::read_dir(&index_dir).expect("the index folder") {
        let path = entry.expect("an entry").path();
        File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_times(FileTimes::new().set_accessed(then).set_modified(then)))
            .unwrap_or_else(|err| panic!("set the time of {}: {err}", path.display()));
    }
    install("lib3");
    assert_eq!(repo.index_downloads(), 2, "{:?}", repo.paths());
}

/// The installer's own R never sees
/// `_R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_`, even when the user's
/// environment file sets it, and without the statement that clears it, it
/// would.
#[test]
fn real_r_install_never_sees_the_elapsed_timeout_variable() {
    if rscript().is_none() {
        return;
    }
    let (dir, lib) = with_lib();
    let renviron = dir.path().join("Renviron");
    fs::write(&renviron, "_R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_=5\n")
        .expect("write the environment file");
    // The fake profile, with each install.packages() call recording the
    // variable as it finds it.
    let fixture = fs::read_to_string(fake_profile()).expect("the fake profile");
    let wrapper = concat!(
        ".fake_install <- install.packages\n",
        r#"install.packages <- function(...) { cat(Sys.getenv("_R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_", "unset"), "\n", file = Sys.getenv("FAKE_TLIM"), append = TRUE); .fake_install(...) }"#,
        "\n",
    );
    let profile = dir.path().join("timeout-profile.R");
    fs::write(&profile, format!("{fixture}{wrapper}")).expect("write the profile");
    let tlim = dir.path().join("tlim.txt");
    let env = [
        ("R_ENVIRON_USER", renviron.to_str().expect("a UTF-8 path")),
        ("R_PROFILE_USER", profile.to_str().expect("a UTF-8 path")),
        ("FAKE_TLIM", tlim.to_str().expect("a UTF-8 path")),
    ];
    let repos = cran();
    let code = installer_code("topA", &plain(Some(lib.as_str()), &repos));
    let seen = |code: &str| {
        let _ = fs::remove_file(&tlim);
        let (status, _, output) = run_with_fake_r(dir.path(), code, &env);
        assert_eq!(status, Some(0), "{output}");
        let seen: Vec<String> = file_lines(&tlim)
            .iter()
            .map(|line| line.trim().to_owned())
            .collect();
        assert!(!seen.is_empty(), "no install.packages() call: {output}");
        seen
    };

    let cleared = seen(&code);
    assert!(cleared.iter().all(|value| value == "unset"), "{cleared:?}");

    let without = code.replacen(UNSET_ELAPSED_TIMEOUT, "", 1);
    assert_ne!(without, code, "no {UNSET_ELAPSED_TIMEOUT:?} in the code");
    let kept = seen(&without);
    assert!(kept.iter().all(|value| value == "5"), "{kept:?}");
}

/// The Windows row: a library whose name holds a percent sign reaches R as
/// written, as the argument after the check's and the probe's code and in an
/// install, whose code file is in a temporary folder named the same way. A
/// name that holds a whole variable, such as `%PATH%`, does not: `cmd.exe`,
/// through which `Rscript.exe` passes its arguments, puts the value in.
#[cfg(windows)]
#[tokio::test]
async fn a_library_named_with_a_percent_sign_reaches_r_as_written() {
    let Some(r) = rscript() else { return };
    let repo = local_repo();
    let lib = repo.dir.path().join("lib 50% x");
    let temp = repo.dir.path().join("tmp 50% x");
    fs::create_dir(&temp).expect("the installs' temporary folder");
    let echo = r
        .clone()
        .arg("-e")
        .arg("cat(commandArgs(TRUE)[1])")
        .arg(&lib);
    let echoed = run_probe(&echo, Some(LIMIT), &Cancel::never()).await;
    assert!(echoed.succeeded(), "{echoed:?}");
    assert_eq!(echoed.stdout.trim_end(), lib.to_string_lossy());

    let request = InstallRequest {
        temp,
        ..repo.request(&r, &["pkgb"], &lib)
    };
    let (result, _) = install(request).await;
    assert_eq!(result, Ok(()));
    assert!(lib.join("pkgb").join("DESCRIPTION").is_file());

    assert_eq!(check(&r, &["pkgb", "absent"], &lib).await, ["absent"]);

    biocversion_in(&lib);
    assert_eq!(probe(&r, &lib).await.as_deref(), Some("3.22"));
}

/// Where the user may not write to R's library, packages go into the
/// personal one, which is made as an interactive R would. A library that the
/// user may write to stays the first, and `NULL` turns the personal one off.
#[cfg(unix)]
#[test]
fn real_r_uses_a_personal_library_where_its_own_is_read_only() {
    use std::os::unix::fs::PermissionsExt;

    use shinytauri_wrapper::r_launch::PERSONAL_LIBRARY;

    if rscript().is_none() {
        return;
    }
    let dir = tempfile::tempdir().expect("a temporary folder");
    let root = dir.path().canonicalize().expect("a real path");
    let shared = root.join("shared");
    fs::create_dir(&shared).expect("a library");
    let mine = root.join("mine/4.6");
    let first = |mode: u32, personal: &Path| {
        fs::set_permissions(&shared, fs::Permissions::from_mode(mode)).expect("set the mode");
        let code = format!("{PERSONAL_LIBRARY}; cat(.libPaths()[1])");
        let out = Command::new(RSCRIPT)
            .args(["-e", &code])
            .stdin(Stdio::null())
            .env("R_PROFILE_USER", root.join("none.R"))
            .env("R_LIBS", &shared)
            .env("R_LIBS_USER", personal)
            .output()
            .expect("run Rscript");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{said}");
        PathBuf::from(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    assert_eq!(first(0o755, &mine), shared);
    assert!(!mine.exists(), "a personal library that nothing needed");
    assert_eq!(first(0o555, Path::new("NULL")), shared);
    assert_eq!(first(0o555, &mine), mine);
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o755)).expect("reset the mode");
    let left = fs::read_dir(&shared).expect("the library").count();
    assert_eq!(left, 0, "files left in the library");
}
