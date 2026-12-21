//! Finding R, and the R code and messages of the `system` backend.

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::process::{ExitInfo, ToolEnd};
use crate::readiness::format_seconds;
use crate::runtimes::Candidate;
use crate::versions::compare_versions;

/// The oldest R the `system` backend starts an app with.
pub const R_MIN_VERSION: &str = "4.4.0";

/// How long the version probe, the package check and the BiocVersion probe
/// may run.
pub const R_COMMAND_LIMIT: Duration = Duration::from_secs(30);

/// How long the install of one package may run.
pub const R_INSTALL_LIMIT: Duration = Duration::from_secs(30 * 60);

/// How long the check of one Linux system library may run.
pub const SYSDEP_CHECK_LIMIT: Duration = Duration::from_secs(30);

/// The R code that prints R's version, as shinyelectron runs it.
pub const VERSION_PROBE: &str = "cat(paste(R.version$major, R.version$minor, sep = '.'))";

/// The version given to an `Rscript` found at a fixed path. It sorts last.
const UNKNOWN_VERSION: &str = "0.0.0";

/// The system whose R layout to search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    Mac,
    Linux,
}

impl Os {
    /// The system this binary was built for.
    pub fn current() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Linux
        }
    }
}

/// The name to run `Rscript` by when it is on the PATH.
pub fn rscript_command(os: Os) -> &'static str {
    match os {
        Os::Windows => "Rscript.exe",
        Os::Mac | Os::Linux => "Rscript",
    }
}

/// Where [`r_candidates`] looks on each system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchRoots {
    /// Folders holding `R-<version>` installs.
    pub windows_r_dirs: Vec<PathBuf>,
    /// The folder holding one folder per R version.
    pub mac_versions_dir: PathBuf,
    /// `Rscript` paths of unknown version.
    pub mac_fixed: Vec<PathBuf>,
    /// The folder holding one folder per R version.
    pub linux_opt_r: PathBuf,
    /// `Rscript` paths of unknown version.
    pub linux_fixed: Vec<PathBuf>,
}

impl SearchRoots {
    /// The places shinyelectron searches.
    pub fn system() -> SearchRoots {
        SearchRoots {
            windows_r_dirs: windows_r_dirs(
                env::var_os("ProgramFiles").as_deref(),
                env::var_os("ProgramFiles(x86)").as_deref(),
            ),
            mac_versions_dir: PathBuf::from("/Library/Frameworks/R.framework/Versions"),
            mac_fixed: vec![
                PathBuf::from("/Library/Frameworks/R.framework/Resources/bin/Rscript"),
                PathBuf::from("/opt/homebrew/bin/Rscript"),
                PathBuf::from("/usr/local/bin/Rscript"),
            ],
            linux_opt_r: PathBuf::from("/opt/R"),
            linux_fixed: vec![
                PathBuf::from("/usr/bin/Rscript"),
                PathBuf::from("/usr/local/bin/Rscript"),
            ],
        }
    }
}

/// `<ProgramFiles>\R`, then `<ProgramFiles(x86)>\R`. A variable that is
/// unset or empty gives its usual value.
fn windows_r_dirs(
    program_files: Option<&OsStr>,
    program_files_x86: Option<&OsStr>,
) -> Vec<PathBuf> {
    [
        (program_files, r"C:\Program Files"),
        (program_files_x86, r"C:\Program Files (x86)"),
    ]
    .into_iter()
    .map(|(value, usual)| {
        let base = value.filter(|v| !v.is_empty()).unwrap_or(OsStr::new(usual));
        Path::new(base).join("R")
    })
    .collect()
}

/// Every `Rscript` in the common install locations of `os`, newest first,
/// by the version each folder name starts with, so CRAN's `4.5-arm64` is
/// 4.5. Versions that compare equal keep the order they were found in.
/// - Windows: each `R-<version>` folder holding `bin\Rscript.exe`.
/// - macOS: each version folder holding `Resources/bin/Rscript`, then each
///   fixed path that exists and is not an `Rscript` listed already, as
///   `0.0.0`. A fixed path that leads through links to a listed one, as
///   `R.framework/Resources` does to `Versions/Current`, is the same R.
/// - Linux: each version folder holding `bin/Rscript`, then each fixed path
///   that exists, as `0.0.0`.
///
/// A version folder's name starts with digits, a dot and a digit. A folder
/// that cannot be read is skipped.
pub fn r_candidates(os: Os, roots: &SearchRoots) -> Vec<Candidate> {
    let mut found = Vec::new();
    match os {
        Os::Windows => {
            for dir in &roots.windows_r_dirs {
                scan(&mut found, dir, &["bin", "Rscript.exe"], |name| {
                    name.strip_prefix("R-")
                });
            }
        }
        Os::Mac => {
            scan(
                &mut found,
                &roots.mac_versions_dir,
                &["Resources", "bin", "Rscript"],
                version_folder,
            );
            for path in &roots.mac_fixed {
                if path.exists() && !found.iter().any(|c| same_file(&c.path, path)) {
                    found.push(unknown_version(path));
                }
            }
        }
        Os::Linux => {
            scan(
                &mut found,
                &roots.linux_opt_r,
                &["bin", "Rscript"],
                version_folder,
            );
            for path in roots.linux_fixed.iter().filter(|path| path.exists()) {
                found.push(unknown_version(path));
            }
        }
    }
    // A stable sort, newest first.
    found
        .sort_by(|a, b| compare_versions(leading_version(&b.version), leading_version(&a.version)));
    found
}

/// The dotted number a version folder's name starts with: `4.5` for CRAN's
/// `4.5-arm64`. shinyelectron compares the whole name, which reads as 4.0,
/// so it puts such folders in name order, oldest first.
fn leading_version(name: &str) -> &str {
    let end = name
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(name.len());
    name[..end].trim_end_matches('.')
}

/// Whether `a` and `b` are the same file: the same path, or two paths that
/// links lead to the same file.
fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (fs::canonicalize(a), fs::canonicalize(b)),
            (Ok(a), Ok(b)) if a == b
        )
}

/// Add each folder in `dir` that `version_of` gives a version for and that
/// holds `rscript`.
fn scan(
    found: &mut Vec<Candidate>,
    dir: &Path,
    rscript: &[&str],
    version_of: impl Fn(&str) -> Option<&str>,
) {
    for name in folder_names(dir) {
        let Some(version) = version_of(&name) else {
            continue;
        };
        let path = rscript
            .iter()
            .fold(dir.join(&name), |path, part| path.join(part));
        if path.exists() {
            found.push(Candidate {
                version: version.to_string(),
                path,
            });
        }
    }
}

/// The names in `dir`, sorted, as Node's `readdirSync` gives them on macOS
/// and Linux, so that equal versions keep a fixed order. A folder that cannot
/// be read gives none, and a name that is not valid Unicode is left out.
pub(crate) fn folder_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

/// `name` itself when it is a version folder's name.
fn version_folder(name: &str) -> Option<&str> {
    starts_with_version(name).then_some(name)
}

/// Whether `name` starts with digits, a dot and a digit: shinyelectron's
/// `/^\d+\.\d+/`.
pub(crate) fn starts_with_version(name: &str) -> bool {
    let bytes = name.as_bytes();
    let major = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    major > 0
        && bytes.get(major) == Some(&b'.')
        && bytes.get(major + 1).is_some_and(u8::is_ascii_digit)
}

fn unknown_version(path: &Path) -> Candidate {
    Candidate {
        version: UNKNOWN_VERSION.to_string(),
        path: path.to_path_buf(),
    }
}

/// The R code that starts the app on `127.0.0.1:<port>`. In the paths, `\`
/// becomes `/` and quotes are escaped, so a path with spaces, apostrophes or
/// accents reaches R as it is. Library paths, when given, go in front of R's
/// own.
pub fn launch_code(app_path: &str, port: u16, lib_paths: &[String]) -> String {
    let app = app_path
        .replace('\\', "/")
        .replace('\'', "\\'")
        .replace('"', "\\\"");
    let run = format!(
        "shiny::runApp('{app}', port = {port}, host = '127.0.0.1', launch.browser = FALSE)"
    );
    if lib_paths.is_empty() {
        return run;
    }
    let libs = lib_paths
        .iter()
        .map(|path| r_path_literal(path))
        .collect::<Vec<_>>()
        .join(", ");
    format!(".libPaths(c({libs}, .libPaths())); {run}")
}

/// `path` as an R string: double-quoted, with `\` turned into `/` and `"`
/// escaped, so a folder with spaces, apostrophes, quotes or accents reaches R
/// as it is.
pub fn r_path_literal(path: &str) -> String {
    format!("\"{}\"", path.replace('\\', "/").replace('"', "\\\""))
}

/// `text` as an R string, with upstream's four escapes (`rString`):
/// `\` as `\\`, `"` as `\"`, a line feed as `\n` and a carriage return as
/// `\r`. Nothing else changes, so a Windows path keeps its `\`.
pub fn r_string_literal(text: &str) -> String {
    let mut literal = String::with_capacity(text.len() + 2);
    literal.push('"');
    for c in text.chars() {
        match c {
            '\\' => literal.push_str(r"\\"),
            '"' => literal.push_str(r#"\""#),
            '\n' => literal.push_str(r"\n"),
            '\r' => literal.push_str(r"\r"),
            c => literal.push(c),
        }
    }
    literal.push('"');
    literal
}

/// `name` with everything but ASCII letters, digits, `.`, `_` and `-` removed.
pub fn clean_package_name(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect()
}

/// The R code that prints, one per line, which of `packages` are not
/// installed. It reads the library the launch will use from the argument
/// after the code, `Rscript -e <code> <lib>`, and looks in it before R's
/// own libraries, as the launch puts it in front of them; with no argument,
/// in R's own libraries. The code holds no path: R's front end on
/// macOS and Linux halves the backslashes of `-e` code, not of arguments.
pub fn missing_packages_code(packages: &[String]) -> String {
    let names = quoted(packages.iter().map(|p| clean_package_name(p)), ",");
    format!(
        r#"lib <- commandArgs(TRUE)[1]; cat(setdiff(c({names}), rownames(installed.packages(lib.loc = if (is.na(lib)) NULL else c(lib, .libPaths())))), sep="\n")"#
    )
}

/// The package names in the package check's output: one per line, trimmed,
/// with empty lines left out.
pub fn parse_package_names(stdout: &str) -> Vec<String> {
    stdout
        .split('\n')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(String::from)
        .collect()
}

/// The missing packages in the package check's output: the lines of
/// [`parse_package_names`] that equal a cleaned name in `requested`, so a
/// line an R profile prints is never taken for a package.
pub fn parse_missing_names(stdout: &str, requested: &[String]) -> Vec<String> {
    let requested: Vec<String> = requested.iter().map(|p| clean_package_name(p)).collect();
    parse_package_names(stdout)
        .into_iter()
        .filter(|name| requested.contains(name))
        .collect()
}

/// What [`installer_code`] needs besides the package: the library, the
/// repositories and the three options of upstream's `rInstallCode()`.
#[derive(Clone, Copy, Debug)]
pub struct InstallerOptions<'a> {
    /// The library to install into, or `None` for R's default library.
    pub lib: Option<&'a str>,
    /// The repositories; with none, R's own `getOption("repos")`.
    pub repos: &'a [String],
    /// A file R writes its process id into first, if any.
    pub pid_file: Option<&'a str>,
    /// A folder through which the R process of each package shares the
    /// repository indexes R read, if any.
    pub index_dir: Option<&'a str>,
    /// Whether the package itself is installed only when it is missing, or
    /// older than a package of its set requires: true for every package
    /// after the first of an install.
    pub if_still_missing: bool,
}

/// Puts the user's personal library first, and makes it, when the user may
/// not write to R's first library. An R that asks questions offers the same,
/// and one that cannot ask ends with "unable to install packages".
pub const PERSONAL_LIBRARY: &str = concat!(
    r#"local({ mark <- tempfile("shinytauri-", .libPaths()[1]); "#,
    "if (dir.create(mark, showWarnings = FALSE)) unlink(mark, recursive = TRUE) else { ",
    r#"mine <- strsplit(Sys.getenv("R_LIBS_USER"), .Platform$path.sep, fixed = TRUE)[[1]][1]; "#,
    r#"if (!mine %in% c(NA, "", "NULL")) { "#,
    "dir.create(mine, showWarnings = FALSE, recursive = TRUE); ",
    ".libPaths(c(mine, .libPaths())) } } })",
);

/// The R code that installs `package` and everything it needs to run, and
/// fails unless it loads, it is in the library and every package it needs
/// is installed: upstream's `rInstallCode()`
/// (`a947dca:inst/electron/backends/dependency-checker.js:247-323`), one
/// line of statements joined by `"; "`, with four departures: no
/// `quiet = TRUE`, so R's output reaches the install error; R's own
/// `getOption("repos")` when there are no repositories; the profile named
/// `shinytauri-profile-`; and `_R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_`
/// cleared before any install, so `R CMD INSTALL` stays in R's process
/// group.
///
/// The code works out the package's whole `Depends`, `Imports` and
/// `LinkingTo` tree from the source index, adds every installed package
/// that is older than a package of the tree requires, and installs them
/// one by one in the order of how many packages each reaches, the package
/// itself last; where R installs ready-made builds, those come first in
/// one call. With a library, `R_LIBS_SITE` and a profile of its own put
/// the library first in the R processes `R CMD INSTALL` starts. Strings go
/// through [`r_string_literal`] and the name through
/// [`clean_package_name`], so nothing given can end a string.
pub fn installer_code(package: &str, options: &InstallerOptions<'_>) -> String {
    let p = r_string_literal(&clean_package_name(package));
    let lib = options.lib.map(r_string_literal);
    let lib_arg = lib
        .as_ref()
        .map_or_else(String::new, |lib| format!(", lib = {lib}"));
    let check_lib = lib
        .as_ref()
        .map_or_else(String::new, |lib| format!("lib.loc = {lib}"));
    let install = |packages: &str, kind: Option<&str>| {
        let kind = kind.map_or_else(String::new, |kind| format!(", type = \"{kind}\""));
        format!("install.packages({packages}, repos = r{kind}, dependencies = FALSE{lib_arg})")
    };
    // R keeps each repository index it reads in its temporary folder as
    // `repos_*.rds`; these copy them between there and the index folder,
    // keeping their dates.
    let copy_indexes = |from: &str, to: &str, overwrite: &str| {
        format!(
            r#"try(invisible(file.copy(list.files({from}, "^repos_.*[.]rds$", full.names = TRUE), {to}, overwrite = {overwrite}, copy.date = TRUE)), silent = TRUE)"#
        )
    };
    let index_dir = options.index_dir.map(r_string_literal);
    // The package itself, or nothing when it may be there and is.
    let itself = if options.if_still_missing {
        format!(
            "(if ({p} %in% rownames(installed.packages({check_lib})) && !({p} %in% old)) character(0) else {p})"
        )
    } else {
        p.clone()
    };
    let repos = if options.repos.is_empty() {
        r#"getOption("repos")"#.to_owned()
    } else {
        let literals: Vec<String> = options.repos.iter().map(|r| r_string_literal(r)).collect();
        format!("c({})", literals.join(", "))
    };

    let mut code: Vec<String> = Vec::new();
    if let Some(pid_file) = options.pid_file {
        code.push(format!(
            "try(writeLines(as.character(Sys.getpid()), {}))",
            r_string_literal(pid_file)
        ));
    }
    code.push(r#"Sys.unsetenv("_R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_")"#.to_owned());
    if let Some(lib) = &lib {
        code.push(format!(
            "Sys.setenv(R_LIBS_SITE = paste(unique(c({lib}, .Library.site)), collapse = .Platform$path.sep))"
        ));
        code.push(r#"prof <- tempfile("shinytauri-profile-", fileext = ".R")"#.to_owned());
        code.push(format!(
            r#"writeLines(c("local({{", paste0("  f <- ", deparse(Sys.getenv("R_PROFILE_USER"))), "  if (!nzchar(f)) f <- if (file.exists('.Rprofile')) '.Rprofile' else '~/.Rprofile'", "  if (file.exists(f)) try(source(f))", "}})", paste0(".libPaths(c(", deparse({lib}), ", .libPaths()))")), prof)"#
        ));
        code.push("Sys.setenv(R_PROFILE_USER = prof)".to_owned());
    } else {
        code.push(PERSONAL_LIBRARY.to_owned());
    }
    if let Some(dir) = &index_dir {
        code.push(copy_indexes(dir, "tempdir()", "FALSE"));
    }
    code.push(format!("r <- {repos}"));
    code.push(match &lib {
        Some(lib) => format!("libs <- c({lib}, .libPaths())"),
        None => "libs <- .libPaths()".to_owned(),
    });
    code.extend(
        [
            "have <- function() rownames(installed.packages(lib.loc = libs))",
            r#"w <- c("Depends", "Imports", "LinkingTo")"#,
            r#"src <- available.packages(repos = r, type = "source")"#,
        ]
        .map(str::to_owned),
    );
    code.push(format!(
        "need <- unique(c({p}, tools::package_dependencies({p}, db = src, which = w, recursive = TRUE)[[1L]]))"
    ));
    // Installed packages that are older than a package of the set requires.
    code.extend(
        [
            "inst <- installed.packages(lib.loc = libs)",
            r#"inst <- inst[!duplicated(inst[, "Package"]), , drop = FALSE]"#,
            r#"specs <- trimws(unlist(strsplit(src[intersect(need, rownames(src)), w], ",")))"#,
            r#"specs <- specs[!is.na(specs) & grepl("(", specs, fixed = TRUE)]"#,
            concat!(
                "old <- unlist(lapply(specs, function(s) { ",
                r#"at <- regexpr("(", s, fixed = TRUE); name <- trimws(substr(s, 1, at - 1)); "#,
                "cond <- substring(s, at + 1); ",
                r#"op <- regmatches(cond, regexpr("[<>=!]+", cond)); "#,
                r#"ver <- regmatches(cond, regexpr("[0-9][0-9.-]*", cond)); "#,
                r#"v <- inst[match(name, inst[, "Package"]), "Version"]; "#,
                "if (is.na(v) || length(op) != 1 || length(ver) != 1 || ",
                "do.call(op, list(package_version(v), package_version(ver)))) NULL else name }))",
            ),
            r#"base <- inst[inst[, "Priority"] %in% "base", "Package"]"#,
        ]
        .map(str::to_owned),
    );
    code.push(format!(
        "todo <- setdiff(c(setdiff(union(setdiff(need, have()), old), {p}), {itself}), base)"
    ));
    code.push(
        "todo <- todo[order(lengths(tools::package_dependencies(todo, db = src, which = w, recursive = TRUE)[todo]))]"
            .to_owned(),
    );
    code.push(format!(
        concat!(
            r#"if (.Platform$pkgType != "source") {{ "#,
            r#"options(install.packages.compile.from.source = "never"); "#,
            r#"bin <- available.packages(repos = r, type = "binary"); "#,
            "ready <- intersect(todo, rownames(bin)); ",
            "both <- intersect(ready, rownames(src)); ",
            r#"newer <- package_version(src[both, "Version"], strict = FALSE) > "#,
            r#"package_version(bin[both, "Version"], strict = FALSE); "#,
            r#"ready <- setdiff(ready, both[(src[both, "NeedsCompilation"] %in% "no" & newer) %in% TRUE]); "#,
            r#"pure <- rownames(src)[src[, "NeedsCompilation"] %in% "no"]; "#,
            "if (length(ready) > 0) {binary}; ",
            "for (q in setdiff(todo, ready)) if (q %in% pure) {source} else {both} ",
            "}} else for (q in todo) {plain}",
        ),
        binary = install("ready", Some("binary")),
        source = install("q", Some("source")),
        both = install("q", Some("both")),
        plain = install("q", None),
    ));
    if let Some(dir) = &index_dir {
        code.push(copy_indexes("tempdir()", dir, "TRUE"));
    }
    code.push(format!(
        r#"ok <- tryCatch({{ loadNamespace({p}, lib.loc = libs); TRUE }}, error = function(e) {{ message("Error: ", conditionMessage(e)); FALSE }})"#
    ));
    code.push(format!(
        "gone <- setdiff(need, have()); if (!({p} %in% rownames(installed.packages({check_lib})))) gone <- union({p}, gone)"
    ));
    code.extend(
        [
            r#"if (length(gone) > 0) message("Packages that did not install: ", paste(gone, collapse = ", "))"#,
            "if (!ok || length(gone) > 0) quit(status = 1)",
        ]
        .map(str::to_owned),
    );
    code.join("; ")
}

/// The R code that prints the version of BiocVersion in the library given
/// as the argument after the code, `Rscript -e <code> <lib>`, or in any of
/// R's libraries when there is no argument, and only the two newlines when
/// it is not there. A newline before and after keeps the
/// version on a line of its own, apart from anything a profile prints. Each
/// `\n` is R's escape, so the code itself holds no newline, and it holds no
/// path.
pub fn biocversion_code() -> String {
    r#"lib <- commandArgs(TRUE)[1]; cat("\n", tryCatch(format(packageVersion("BiocVersion", lib.loc = if (is.na(lib)) NULL else lib)), error = function(e) ""), "\n", sep = "")"#.to_owned()
}

/// The Bioconductor release in the BiocVersion probe's output: the first two
/// parts of the version on its last line that is not blank, such as `3.23`
/// for `3.23.1`, when both are digits.
pub fn biocversion_release(output: &str) -> Option<String> {
    let last = output
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())?;
    let mut parts = last.split('.');
    let (major, minor) = (parts.next()?, parts.next()?);
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    (digits(major) && digits(minor)).then(|| format!("{major}.{minor}"))
}

/// The Linux families whose system libraries a dependency file can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinuxFamily {
    Debian,
    Fedora,
}

/// The family of the Linux whose `/etc/os-release` is `os_release`: the
/// whole text against `/debian|ubuntu/i`, then `/fedora|rhel|centos/i`.
pub fn linux_family(os_release: &str) -> Option<LinuxFamily> {
    let text = os_release.to_ascii_lowercase();
    let mentions = |words: &[&str]| words.iter().any(|word| text.contains(word));
    if mentions(&["debian", "ubuntu"]) {
        Some(LinuxFamily::Debian)
    } else if mentions(&["fedora", "rhel", "centos"]) {
        Some(LinuxFamily::Fedora)
    } else {
        None
    }
}

/// The command that installs the system libraries `names`.
pub fn system_deps_command(family: LinuxFamily, names: &[String]) -> String {
    let manager = match family {
        LinuxFamily::Debian => "apt",
        LinuxFamily::Fedora => "dnf",
    };
    format!("sudo {manager} install {}", names.join(" "))
}

/// A line of R code the user can paste to install `packages`. The names are
/// cleaned as the package check cleans them, and `"` is dropped from the
/// repositories, as shinyelectron's installer does.
pub fn install_hint(packages: &[String], repos: &[String]) -> String {
    let names = quoted(packages.iter().map(|p| clean_package_name(p)), ", ");
    if repos.is_empty() {
        return format!("install.packages(c({names}))");
    }
    let repos = quoted(repos.iter().map(|r| r.replace('"', "")), ", ");
    format!("install.packages(c({names}), repos = c({repos}))")
}

/// Each item in double quotes, joined by `separator`.
fn quoted(items: impl Iterator<Item = String>, separator: &str) -> String {
    items
        .map(|item| format!("\"{item}\""))
        .collect::<Vec<_>>()
        .join(separator)
}

/// The error for an R older than [`R_MIN_VERSION`], as shinyelectron words it.
pub fn too_old_message(found: &str) -> String {
    format!(
        "This app requires R {R_MIN_VERSION} or newer, but the R found on your system is {found}.\n\nPlease update R from https://www.r-project.org and try again."
    )
}

/// The error for packages the app needs that are not installed.
pub fn missing_packages_message(missing: &[String]) -> String {
    format!(
        "This app needs R packages that are not installed: {}.\n\nInstall them in R, then press Retry.",
        missing.join(", ")
    )
}

/// A time limit in words, as shinyelectron's `limitInWords` writes it:
/// whole minutes in minutes (`30 minutes`, `1 minute`), anything else by
/// [`format_seconds`].
pub fn limit_in_words(limit: Duration) -> String {
    let ms = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
    if ms % 60_000 != 0 {
        return format_seconds(ms);
    }
    let minutes = ms / 60_000;
    let plural = if minutes == 1 { "" } else { "s" };
    format!("{minutes} minute{plural}")
}

/// The `install_error` message for an install of `package` that ended
/// this way, or `None` when it succeeded or was canceled. `lines` are
/// the last lines R wrote that are not blank (the run's ring), and `limit`
/// the time limit it ran under. A run stopped at its limit fails whatever R
/// then did. Otherwise the message is `Failed to install <package>:` and
/// R's lines, or how R ended when it printed nothing; an exit whose status
/// could not be read is worded as for a crash (`null`).
pub fn install_failed_message(
    package: &str,
    end: &ToolEnd,
    lines: &[String],
    limit: Duration,
) -> Option<String> {
    let said = lines.join("\n");
    let how = match end {
        ToolEnd::Exited(ExitInfo {
            signal: Some(signal),
            ..
        }) => format!("R was stopped by {signal}."),
        ToolEnd::Exited(ExitInfo { code: Some(0), .. }) | ToolEnd::Canceled => return None,
        ToolEnd::Exited(ExitInfo {
            code: Some(code), ..
        }) => format!("R exited with status {code}."),
        ToolEnd::Exited(ExitInfo {
            code: None,
            signal: None,
        }) => "R exited with status null.".to_owned(),
        ToolEnd::TimedOut => {
            let tail = if said.is_empty() {
                String::new()
            } else {
                format!("\n{said}")
            };
            return Some(format!(
                "The install of {package} did not finish within {}.{tail}",
                limit_in_words(limit)
            ));
        }
        ToolEnd::NotStarted(err) => format!("Rscript could not be started: {err}"),
    };
    let said = if said.is_empty() { how } else { said };
    Some(format!("Failed to install {package}:\n{said}"))
}

/// The `install_error` message for an install of `packages` that failed
/// before or around R, such as a folder or a lock it could not use.
pub fn could_not_install(packages: &[String], error: &str) -> String {
    format!("Could not install {}: {error}", packages.join(", "))
}

/// The `install_error` message for an install of `packages` that could not
/// use `folder`, the library or the folder of its lock, for `err` (upstream's `folderFailure`): a folder this app cannot write to says so,
/// any other error is given as it is.
pub fn install_folder_error(packages: &[String], folder: &Path, err: &io::Error) -> String {
    let folder = folder.display();
    match err.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => could_not_install(
            packages,
            &format!("this app cannot write to the folder {folder}."),
        ),
        _ => format!(
            "Could not install {} into the folder {folder}: {err}",
            packages.join(", ")
        ),
    }
}

/// The `install_error` message for an install that stopped before
/// installing `rest` because another install took its lock (upstream's `takenOver`): `library` as given, or `None` for R's default library.
pub fn taken_over_message(library: Option<&Path>, rest: &[String]) -> String {
    let library = library.map_or_else(
        || "R's default library".to_owned(),
        |library| format!("the library {}", library.display()),
    );
    format!(
        "Another install took over {library}, so this one stopped before installing {}.",
        rest.join(", ")
    )
}

/// The `starting_server` message for a line R wrote to stderr, if any.
/// shinyelectron's four rules, tried in its order.
pub fn starting_message(line: &str) -> Option<String> {
    let line = line.trim();
    if line.contains("Listening on") {
        Some("R server listening, loading app...".to_string())
    } else if line.contains("Loading required package") {
        let name = after_last(line, "Loading required package:");
        Some(format!("Loading package: {name}"))
    } else if mentions_font_download(line) {
        Some(line.to_string())
    } else if line.contains("Attaching package") {
        let name: String = after_last(line, "Attaching package:")
            .chars()
            .filter(|c| !matches!(c, '\'' | '\u{2018}' | '\u{2019}'))
            .collect();
        Some(format!("Attaching: {name}"))
    } else {
        None
    }
}

/// The text after the last `marker` in `line`, without leading spaces, or
/// all of `line` when `marker` is not in it. This is what
/// `line.replace(/.*<marker>\s*/, '')` gives in JavaScript.
fn after_last<'a>(line: &'a str, marker: &str) -> &'a str {
    match line.rfind(marker) {
        Some(at) => line[at + marker.len()..].trim_start(),
        None => line,
    }
}

/// Whether `line` matches `/Downloading.*font/i`.
fn mentions_font_download(line: &str) -> bool {
    const DOWNLOADING: &str = "downloading";
    let line = line.to_ascii_lowercase();
    line.find(DOWNLOADING)
        .is_some_and(|at| line[at + DOWNLOADING.len()..].contains("font"))
}

#[cfg(test)]
#[path = "unit_tests/r_launch.rs"]
mod tests;
