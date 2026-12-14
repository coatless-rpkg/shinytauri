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
/// this way, or `None` when it succeeded or was cancelled. `lines` are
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
        ToolEnd::Exited(ExitInfo { code: Some(0), .. }) | ToolEnd::Cancelled => return None,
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
mod tests {
    use super::*;

    /// `base` joined with each part in turn.
    fn under(base: &Path, parts: &[&str]) -> PathBuf {
        parts
            .iter()
            .fold(base.to_path_buf(), |path, part| path.join(part))
    }

    /// Make an empty file at `path`, with its folders.
    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }

    /// Roots that all point at folders that do not exist.
    fn missing_roots(tmp: &Path) -> SearchRoots {
        SearchRoots {
            windows_r_dirs: vec![tmp.join("no-program-files")],
            mac_versions_dir: tmp.join("no-versions"),
            mac_fixed: vec![tmp.join("no-bin/Rscript")],
            linux_opt_r: tmp.join("no-opt-r"),
            linux_fixed: vec![tmp.join("no-bin/Rscript")],
        }
    }

    fn versions(found: &[Candidate]) -> Vec<&str> {
        found.iter().map(|c| c.version.as_str()).collect()
    }

    #[test]
    fn pinned_values() {
        assert_eq!(R_MIN_VERSION, "4.4.0");
        assert_eq!(
            VERSION_PROBE,
            "cat(paste(R.version$major, R.version$minor, sep = '.'))"
        );
        assert_eq!(rscript_command(Os::Windows), "Rscript.exe");
        assert_eq!(rscript_command(Os::Mac), "Rscript");
        assert_eq!(rscript_command(Os::Linux), "Rscript");
    }

    #[test]
    fn r_command_limit_is_30_seconds() {
        assert_eq!(R_COMMAND_LIMIT, Duration::from_secs(30));
    }

    #[test]
    fn system_roots() {
        let roots = SearchRoots::system();
        // Their exact values depend on the environment; see the next test.
        assert_eq!(roots.windows_r_dirs.len(), 2);
        assert!(roots.windows_r_dirs.iter().all(|dir| dir.ends_with("R")));
        assert_eq!(
            roots.mac_versions_dir,
            PathBuf::from("/Library/Frameworks/R.framework/Versions")
        );
        assert_eq!(
            roots.mac_fixed,
            [
                "/Library/Frameworks/R.framework/Resources/bin/Rscript",
                "/opt/homebrew/bin/Rscript",
                "/usr/local/bin/Rscript",
            ]
            .map(PathBuf::from)
        );
        assert_eq!(roots.linux_opt_r, PathBuf::from("/opt/R"));
        assert_eq!(
            roots.linux_fixed,
            ["/usr/bin/Rscript", "/usr/local/bin/Rscript"].map(PathBuf::from)
        );
    }

    #[test]
    fn windows_roots_follow_program_files() {
        let defaults = vec![
            Path::new(r"C:\Program Files").join("R"),
            Path::new(r"C:\Program Files (x86)").join("R"),
        ];
        assert_eq!(windows_r_dirs(None, None), defaults);
        // An empty variable counts as unset, as `||` does in JavaScript.
        assert_eq!(
            windows_r_dirs(Some(OsStr::new("")), Some(OsStr::new(""))),
            defaults
        );
        assert_eq!(
            windows_r_dirs(Some(OsStr::new(r"D:\Apps")), Some(OsStr::new(r"D:\Apps86"))),
            vec![
                Path::new(r"D:\Apps").join("R"),
                Path::new(r"D:\Apps86").join("R")
            ]
        );
    }

    #[test]
    fn launch_code_without_library_paths() {
        assert_eq!(
            launch_code("/srv/app", 3838, &[]),
            "shiny::runApp('/srv/app', port = 3838, host = '127.0.0.1', launch.browser = FALSE)"
        );
    }

    #[test]
    fn launch_code_escapes_quotes_and_backslashes() {
        assert_eq!(
            launch_code(r#"C:\Users\Bob's "x"\app"#, 3838, &[]),
            r#"shiny::runApp('C:/Users/Bob\'s \"x\"/app', port = 3838, host = '127.0.0.1', launch.browser = FALSE)"#
        );
        assert_eq!(
            launch_code("/Applications/Sales Dashboard.app/Bob's Café", 4000, &[]),
            r#"shiny::runApp('/Applications/Sales Dashboard.app/Bob\'s Café', port = 4000, host = '127.0.0.1', launch.browser = FALSE)"#
        );
    }

    #[test]
    fn launch_code_with_library_paths() {
        assert_eq!(
            launch_code("/a", 4000, &[r#"C:\lib "1""#.into(), "/l2".into()]),
            r#".libPaths(c("C:/lib \"1\"", "/l2", .libPaths())); shiny::runApp('/a', port = 4000, host = '127.0.0.1', launch.browser = FALSE)"#
        );
    }

    #[test]
    fn install_hint_and_check_output() {
        assert_eq!(
            install_hint(
                &["a".into(), "b".into()],
                &["https://cloud.r-project.org".into()]
            ),
            r#"install.packages(c("a", "b"), repos = c("https://cloud.r-project.org"))"#
        );
        assert_eq!(
            install_hint(&["a".into()], &[]),
            r#"install.packages(c("a"))"#
        );
        assert_eq!(
            parse_package_names("bslib\r\nshiny\r\n\r\n"),
            vec!["bslib", "shiny"]
        );
    }

    #[test]
    fn package_names_keep_only_safe_characters() {
        assert_eq!(clean_package_name("data.table"), "data.table");
        assert_eq!(clean_package_name("my_pkg-2"), "my_pkg-2");
        assert_eq!(clean_package_name(r#"x"); system("y"#), "xsystemy");
        assert_eq!(clean_package_name("caf\u{e9}"), "caf");
        assert_eq!(parse_package_names("  a \n\nb"), vec!["a", "b"]);
        assert!(parse_package_names("").is_empty());
    }

    #[test]
    fn install_hint_stays_valid_r() {
        // Names as the package check writes them; quotes dropped from
        // repositories, as shinyelectron's installer does.
        assert_eq!(
            install_hint(
                &["bs;lib".into()],
                &[r#"https://x"y"#.into(), "https://z".into()]
            ),
            r#"install.packages(c("bslib"), repos = c("https://xy", "https://z"))"#
        );
    }

    #[test]
    fn pinned_limits() {
        assert_eq!(R_INSTALL_LIMIT, Duration::from_secs(1800));
        assert_eq!(SYSDEP_CHECK_LIMIT, Duration::from_secs(30));
    }

    /// Upstream's four escapes, and nothing else changes.
    #[test]
    fn r_string_literal_rows() {
        assert_eq!(
            r_string_literal(r"C:\Users\me\R lib\"),
            r#""C:\\Users\\me\\R lib\\""#
        );
        assert_eq!(
            r_string_literal(r#"https://example.org/a"b"#),
            r#""https://example.org/a\"b""#
        );
        assert_eq!(r_string_literal("a\nb\r"), r#""a\nb\r""#);
        assert_eq!(r_string_literal("/x/y"), r#""/x/y""#);
        assert_eq!(r_string_literal("Zoë"), "\"Zoë\"");
    }

    /// The library comes as the argument after the code, so the code
    /// holds no path.
    #[test]
    fn the_check_takes_its_library_as_an_argument() {
        assert_eq!(
            missing_packages_code(&["shiny".into(), "bs;lib".into()]),
            r#"lib <- commandArgs(TRUE)[1]; cat(setdiff(c("shiny","bslib"), rownames(installed.packages(lib.loc = if (is.na(lib)) NULL else c(lib, .libPaths())))), sep="\n")"#
        );
    }

    #[test]
    fn only_requested_names_count_as_missing() {
        assert_eq!(
            parse_missing_names(
                "Welcome to R!\r\nrematch\n\nshiny\n",
                &["rematch".into(), "shiny".into(), "bslib".into()]
            ),
            ["rematch", "shiny"]
        );
        // The check prints cleaned names, so they are compared cleaned.
        assert_eq!(parse_missing_names("bslib", &["bs;lib".into()]), ["bslib"]);
    }

    /// The installer for `rematch` with these options and no others.
    fn rematch_with(options: &InstallerOptions<'_>) -> String {
        installer_code("rematch", options)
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

    /// The statement of `code` that starts with `start`, for a statement
    /// that holds no `"; "` itself.
    fn statement<'a>(code: &'a str, start: &str) -> &'a str {
        code.split("; ")
            .find(|statement| statement.starts_with(start))
            .unwrap_or_else(|| panic!("no statement starting {start:?} in {code}"))
    }

    /// Upstream's `rInstallCode()` with every option,
    /// statement by statement, with the four departures: no `quiet`,
    /// `getOption("repos")` for no repositories (not shown here), the
    /// `shinytauri-profile-` prefix, and the elapsed-time variable cleared
    /// right after the pid line.
    #[test]
    fn installer_code_is_upstreams() {
        let repos = ["https://cloud.r-project.org".to_owned()];
        let code = rematch_with(&InstallerOptions {
            lib: Some("/l"),
            repos: &repos,
            pid_file: Some("/p"),
            index_dir: Some("/d"),
            if_still_missing: true,
        });
        let expected = [
            r#"try(writeLines(as.character(Sys.getpid()), "/p"))"#,
            r#"Sys.unsetenv("_R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_")"#,
            r#"Sys.setenv(R_LIBS_SITE = paste(unique(c("/l", .Library.site)), collapse = .Platform$path.sep))"#,
            r#"prof <- tempfile("shinytauri-profile-", fileext = ".R")"#,
            r#"writeLines(c("local({", paste0("  f <- ", deparse(Sys.getenv("R_PROFILE_USER"))), "  if (!nzchar(f)) f <- if (file.exists('.Rprofile')) '.Rprofile' else '~/.Rprofile'", "  if (file.exists(f)) try(source(f))", "})", paste0(".libPaths(c(", deparse("/l"), ", .libPaths()))")), prof)"#,
            r#"Sys.setenv(R_PROFILE_USER = prof)"#,
            r#"try(invisible(file.copy(list.files("/d", "^repos_.*[.]rds$", full.names = TRUE), tempdir(), overwrite = FALSE, copy.date = TRUE)), silent = TRUE)"#,
            r#"r <- c("https://cloud.r-project.org")"#,
            r#"libs <- c("/l", .libPaths())"#,
            r#"have <- function() rownames(installed.packages(lib.loc = libs))"#,
            r#"w <- c("Depends", "Imports", "LinkingTo")"#,
            r#"src <- available.packages(repos = r, type = "source")"#,
            r#"need <- unique(c("rematch", tools::package_dependencies("rematch", db = src, which = w, recursive = TRUE)[[1L]]))"#,
            r#"inst <- installed.packages(lib.loc = libs)"#,
            r#"inst <- inst[!duplicated(inst[, "Package"]), , drop = FALSE]"#,
            r#"specs <- trimws(unlist(strsplit(src[intersect(need, rownames(src)), w], ",")))"#,
            r#"specs <- specs[!is.na(specs) & grepl("(", specs, fixed = TRUE)]"#,
            r#"old <- unlist(lapply(specs, function(s) { at <- regexpr("(", s, fixed = TRUE); name <- trimws(substr(s, 1, at - 1)); cond <- substring(s, at + 1); op <- regmatches(cond, regexpr("[<>=!]+", cond)); ver <- regmatches(cond, regexpr("[0-9][0-9.-]*", cond)); v <- inst[match(name, inst[, "Package"]), "Version"]; if (is.na(v) || length(op) != 1 || length(ver) != 1 || do.call(op, list(package_version(v), package_version(ver)))) NULL else name }))"#,
            r#"base <- inst[inst[, "Priority"] %in% "base", "Package"]"#,
            r#"todo <- setdiff(c(setdiff(union(setdiff(need, have()), old), "rematch"), (if ("rematch" %in% rownames(installed.packages(lib.loc = "/l")) && !("rematch" %in% old)) character(0) else "rematch")), base)"#,
            r#"todo <- todo[order(lengths(tools::package_dependencies(todo, db = src, which = w, recursive = TRUE)[todo]))]"#,
            r#"if (.Platform$pkgType != "source") { options(install.packages.compile.from.source = "never"); bin <- available.packages(repos = r, type = "binary"); ready <- intersect(todo, rownames(bin)); both <- intersect(ready, rownames(src)); newer <- package_version(src[both, "Version"], strict = FALSE) > package_version(bin[both, "Version"], strict = FALSE); ready <- setdiff(ready, both[(src[both, "NeedsCompilation"] %in% "no" & newer) %in% TRUE]); pure <- rownames(src)[src[, "NeedsCompilation"] %in% "no"]; if (length(ready) > 0) install.packages(ready, repos = r, type = "binary", dependencies = FALSE, lib = "/l"); for (q in setdiff(todo, ready)) if (q %in% pure) install.packages(q, repos = r, type = "source", dependencies = FALSE, lib = "/l") else install.packages(q, repos = r, type = "both", dependencies = FALSE, lib = "/l") } else for (q in todo) install.packages(q, repos = r, dependencies = FALSE, lib = "/l")"#,
            r#"try(invisible(file.copy(list.files(tempdir(), "^repos_.*[.]rds$", full.names = TRUE), "/d", overwrite = TRUE, copy.date = TRUE)), silent = TRUE)"#,
            r#"ok <- tryCatch({ loadNamespace("rematch", lib.loc = libs); TRUE }, error = function(e) { message("Error: ", conditionMessage(e)); FALSE })"#,
            r#"gone <- setdiff(need, have()); if (!("rematch" %in% rownames(installed.packages(lib.loc = "/l")))) gone <- union("rematch", gone)"#,
            r#"if (length(gone) > 0) message("Packages that did not install: ", paste(gone, collapse = ", "))"#,
            r#"if (!ok || length(gone) > 0) quit(status = 1)"#,
        ];
        assert_eq!(code, expected.join("; "));
        // The code file holds one line, as upstream's does.
        assert!(!code.contains('\n'), "{code}");
    }

    /// The statement comes right after the pid line, or first without
    /// one, once, before any `install.packages(`.
    #[test]
    fn the_code_clears_the_elapsed_timeout_variable() {
        let unset = r#"Sys.unsetenv("_R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_")"#;
        let with_pid = rematch_with(&InstallerOptions {
            pid_file: Some("/p"),
            ..BARE
        });
        for (code, at) in [(with_pid, 1), (rematch_with(&BARE), 0)] {
            assert_eq!(code.split("; ").nth(at), Some(unset), "{code}");
            assert_eq!(code.matches(unset).count(), 1, "{code}");
            let first_install = code.find("install.packages(").expect("an install");
            assert!(code.find(unset) < Some(first_install), "{code}");
        }
    }

    /// R's default library has no site or profile lines, no
    /// `lib = `, and `installed.packages()` with no library.
    #[test]
    fn without_a_library_there_is_no_site_or_profile_line() {
        let code = rematch_with(&InstallerOptions {
            if_still_missing: true,
            ..BARE
        });
        assert!(!code.contains("R_LIBS_SITE"), "{code}");
        assert!(!code.contains("R_PROFILE_USER"), "{code}");
        assert_eq!(statement(&code, "libs <- "), "libs <- .libPaths()");
        assert!(
            statement(&code, "todo <- setdiff(")
                .contains(r#"(if ("rematch" %in% rownames(installed.packages()) && "#),
            "{code}"
        );
        assert!(
            code.contains(
                r#"; gone <- setdiff(need, have()); if (!("rematch" %in% rownames(installed.packages()))) gone <- "#
            ),
            "{code}"
        );
        assert!(!code.contains("lib = "), "{code}");
    }

    /// The pid line, the index lines and the install-once term
    /// come only with their options.
    #[test]
    fn the_optional_lines() {
        let code = rematch_with(&BARE);
        assert!(!code.starts_with("try(writeLines("), "{code}");
        assert!(!code.contains("repos_.*[.]rds"), "{code}");
        assert_eq!(
            statement(&code, "todo <- setdiff("),
            r#"todo <- setdiff(c(setdiff(union(setdiff(need, have()), old), "rematch"), "rematch"), base)"#
        );
    }

    /// Without a library of its own, the install first looks for one that the
    /// user may write to. With one, nothing else is used.
    #[test]
    fn only_rs_own_library_needs_a_writable_one() {
        assert!(rematch_with(&BARE).contains(PERSONAL_LIBRARY));
        let code = rematch_with(&InstallerOptions {
            lib: Some("/l"),
            ..BARE
        });
        assert!(!code.contains("R_LIBS_USER"), "{code}");
    }

    /// What the package needs to run, never its
    /// suggestions, each package named, and a failing end.
    #[test]
    fn the_tree_without_suggestions() {
        let code = rematch_with(&BARE);
        assert!(
            code.contains(r#"w <- c("Depends", "Imports", "LinkingTo")"#),
            "{code}"
        );
        assert!(code.contains("which = w, recursive = TRUE"), "{code}");
        assert!(code.contains("dependencies = FALSE"), "{code}");
        assert!(!code.contains("Suggests"), "{code}");
        assert!(code.ends_with("quit(status = 1)"), "{code}");
    }

    /// The package name is cleaned wherever it goes.
    #[test]
    fn an_unsafe_name_is_cleaned_everywhere() {
        let code = installer_code(
            r#"re"match);x"#,
            &InstallerOptions {
                lib: Some("/l"),
                if_still_missing: true,
                ..BARE
            },
        );
        let named = code.matches("rematchx").count();
        assert!(named > 0, "{code}");
        assert_eq!(code.matches(r#""rematchx""#).count(), named, "{code}");
        assert!(!code.contains(r#"re"match"#), "{code}");
        assert!(!code.contains(r#"re\"match"#), "{code}");
    }

    /// Repositories and the library reach R as `r_string_literal`
    /// writes them, `\` and `"` kept, so none can end its string.
    #[test]
    fn strings_keep_their_backslashes_and_quotes() {
        let repos = [
            r"file:///C:\repo\".to_owned(),
            r#"https://example.org/a"b"#.to_owned(),
            r#"https://x.example/"); system("echo pwned"#.to_owned(),
        ];
        let lib = r"C:\Users\me\R lib\";
        let code = rematch_with(&InstallerOptions {
            lib: Some(lib),
            repos: &repos,
            ..BARE
        });
        let literals: Vec<String> = repos.iter().map(|r| r_string_literal(r)).collect();
        let lib = r_string_literal(lib);
        // The third address holds "; ", so the statements are found whole.
        let r = format!(
            "; r <- c({}); libs <- c({lib}, .libPaths()); ",
            literals.join(", ")
        );
        assert!(code.contains(&r), "no {r:?} in {code}");
        assert!(code.contains(&format!(", lib = {lib})")), "{code}");
        assert!(!code.contains(r#"x.example/"); system("#), "{code}");
    }

    /// An empty repository list reads R's own setting.
    #[test]
    fn no_repositories_read_getoption() {
        let code = rematch_with(&BARE);
        assert_eq!(statement(&code, "r <- "), r#"r <- getOption("repos")"#);
        assert!(!code.contains("r <- c()"), "{code}");
    }

    /// R's output is not silenced, and the profile has shinytauri's
    /// name.
    #[test]
    fn no_quiet_and_shinytaurus_profile() {
        let code = rematch_with(&InstallerOptions {
            lib: Some("/l"),
            ..BARE
        });
        assert!(!code.contains("quiet"), "{code}");
        assert!(code.contains(r#"tempfile("shinytauri-profile-""#), "{code}");
    }

    #[test]
    fn biocversion_code_and_release() {
        assert_eq!(
            biocversion_code(),
            r#"lib <- commandArgs(TRUE)[1]; cat("\n", tryCatch(format(packageVersion("BiocVersion", lib.loc = if (is.na(lib)) NULL else lib)), error = function(e) ""), "\n", sep = "")"#
        );
        // The fake logs each probe's code on one line.
        assert!(!biocversion_code().contains('\n'));
        assert_eq!(biocversion_release("3.23.1").as_deref(), Some("3.23"));
        assert_eq!(biocversion_release(" 3.24.0\n").as_deref(), Some("3.24"));
        assert_eq!(biocversion_release(""), None);
        assert_eq!(biocversion_release("devel"), None);
        assert_eq!(biocversion_release("3"), None);
        assert_eq!(biocversion_release("3.x.1"), None);
        // A profile's lines come first; only the last line counts.
        assert_eq!(
            biocversion_release("Welcome to R!\n3.23.1").as_deref(),
            Some("3.23")
        );
        assert_eq!(biocversion_release("3.23.1\n").as_deref(), Some("3.23"));
        assert_eq!(
            biocversion_release("Welcome\r\n\r\n3.24.0\r\n").as_deref(),
            Some("3.24")
        );
        assert_eq!(biocversion_release("3.23.1\nWelcome"), None);
        assert_eq!(biocversion_release("Welcome to R!"), None);
    }

    #[test]
    fn linux_families() {
        assert_eq!(
            linux_family("NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\n"),
            Some(LinuxFamily::Debian)
        );
        assert_eq!(
            linux_family("ID=\"rocky\"\nID_LIKE=\"rhel fedora\"\n"),
            Some(LinuxFamily::Fedora)
        );
        assert_eq!(linux_family("ID=arch\n"), None);
        // In any case, as `/debian|ubuntu/i` matches.
        assert_eq!(linux_family("NAME=UBUNTU"), Some(LinuxFamily::Debian));
        assert_eq!(linux_family("NAME=CentOS"), Some(LinuxFamily::Fedora));
    }

    #[test]
    fn system_deps_commands() {
        assert_eq!(
            system_deps_command(LinuxFamily::Debian, &["libx-dev".into(), "liby-dev".into()]),
            "sudo apt install libx-dev liby-dev"
        );
        assert_eq!(
            system_deps_command(LinuxFamily::Fedora, &["a".into()]),
            "sudo dnf install a"
        );
    }

    #[test]
    fn messages() {
        assert_eq!(
            too_old_message("4.3.3"),
            "This app requires R 4.4.0 or newer, but the R found on your system is 4.3.3.\n\nPlease update R from https://www.r-project.org and try again."
        );
        assert_eq!(
            missing_packages_message(&["a".into(), "b".into()]),
            "This app needs R packages that are not installed: a, b.\n\nInstall them in R, then press Retry."
        );
    }

    /// R's last lines after the first line, or how R ended when it
    /// printed nothing; the time limit named as it was in force.
    #[test]
    fn install_failure_messages() {
        let exited = |code, signal: Option<&str>| {
            ToolEnd::Exited(ExitInfo {
                code,
                signal: signal.map(str::to_owned),
            })
        };
        let message = |end: &ToolEnd, lines: &[&str], limit: Duration| {
            let lines: Vec<String> = lines.iter().map(|&line| line.to_owned()).collect();
            install_failed_message("rematch", end, &lines, limit)
        };
        let silent = |end: &ToolEnd| message(end, &[], R_INSTALL_LIMIT);
        assert_eq!(
            message(
                &exited(Some(1), None),
                &["Error: x", "Packages that did not install: rematch"],
                R_INSTALL_LIMIT
            )
            .as_deref(),
            Some("Failed to install rematch:\nError: x\nPackages that did not install: rematch")
        );
        assert_eq!(
            silent(&exited(Some(1), None)).as_deref(),
            Some("Failed to install rematch:\nR exited with status 1.")
        );
        assert_eq!(
            silent(&exited(Some(3221225477), None)).as_deref(),
            Some("Failed to install rematch:\nR exited with status 3221225477.")
        );
        assert_eq!(
            silent(&exited(None, Some("SIGKILL"))).as_deref(),
            Some("Failed to install rematch:\nR was stopped by SIGKILL.")
        );
        // An exit whose status could not be read is worded as for a crash.
        assert_eq!(
            silent(&exited(None, None)).as_deref(),
            Some("Failed to install rematch:\nR exited with status null.")
        );
        assert_eq!(
            silent(&ToolEnd::NotStarted(
                "No such file or directory (os error 2)".into()
            ))
            .as_deref(),
            Some(
                "Failed to install rematch:\nRscript could not be started: No such file or directory (os error 2)"
            )
        );
        assert_eq!(
            silent(&ToolEnd::TimedOut).as_deref(),
            Some("The install of rematch did not finish within 30 minutes.")
        );
        assert_eq!(
            message(&ToolEnd::TimedOut, &["a"], Duration::from_secs(60)).as_deref(),
            Some("The install of rematch did not finish within 1 minute.\na")
        );
        assert_eq!(
            message(&ToolEnd::TimedOut, &[], Duration::from_millis(1500)).as_deref(),
            Some("The install of rematch did not finish within 1.5 seconds.")
        );
        assert_eq!(silent(&exited(Some(0), None)), None);
        assert_eq!(silent(&ToolEnd::Cancelled), None);
    }

    /// Whole minutes in minutes, anything else in seconds, as
    /// shinyelectron's `limitInWords`.
    #[test]
    fn limits_in_words() {
        assert_eq!(limit_in_words(Duration::from_secs(30 * 60)), "30 minutes");
        assert_eq!(limit_in_words(Duration::from_secs(60)), "1 minute");
        assert_eq!(limit_in_words(Duration::from_secs(120)), "2 minutes");
        assert_eq!(limit_in_words(Duration::from_secs(90)), "90 seconds");
        assert_eq!(limit_in_words(Duration::from_secs(1)), "1 second");
    }

    /// Any other failure names every package of the install.
    #[test]
    fn could_not_install_names_every_package() {
        assert_eq!(
            could_not_install(&["a".into(), "b".into()], "boom"),
            "Could not install a, b: boom"
        );
    }

    /// A folder this app cannot write to says so; any other error is
    /// given as it is.
    #[test]
    fn install_folder_errors() {
        let packages = ["a".to_owned(), "b".to_owned()];
        let folder = Path::new("/lib");
        for kind in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::ReadOnlyFilesystem,
        ] {
            assert_eq!(
                install_folder_error(&packages, folder, &io::Error::from(kind)),
                format!(
                    "Could not install a, b: this app cannot write to the folder {}.",
                    folder.display()
                ),
                "{kind:?}"
            );
        }
        let full = io::Error::other("no space left");
        assert_eq!(
            install_folder_error(&packages, folder, &full),
            format!(
                "Could not install a, b into the folder {}: no space left",
                folder.display()
            )
        );
    }

    /// The library as given, or R's default library, and every package
    /// not installed yet.
    #[test]
    fn taken_over_messages() {
        let rest = ["b".to_owned(), "c".to_owned()];
        let library = Path::new("/lib");
        assert_eq!(
            taken_over_message(Some(library), &rest),
            format!(
                "Another install took over the library {}, so this one stopped before installing b, c.",
                library.display()
            )
        );
        assert_eq!(
            taken_over_message(None, &rest[..1]),
            "Another install took over R's default library, so this one stopped before installing b."
        );
    }

    #[test]
    fn stderr_lines_become_progress_messages() {
        assert_eq!(
            starting_message("Listening on http://127.0.0.1:3838").as_deref(),
            Some("R server listening, loading app...")
        );
        assert_eq!(
            starting_message("Loading required package: shiny").as_deref(),
            Some("Loading package: shiny")
        );
        assert_eq!(
            starting_message("  Downloading Google FONT Lato  ").as_deref(),
            Some("Downloading Google FONT Lato")
        );
        assert_eq!(
            starting_message("Attaching package: ‘dplyr’").as_deref(),
            Some("Attaching: dplyr")
        );
        assert_eq!(
            starting_message("Attaching package: 'dplyr'").as_deref(),
            Some("Attaching: dplyr")
        );
        assert_eq!(starting_message("Warning message:"), None);
    }

    #[test]
    fn stderr_rules_match_as_shinyelectron_does() {
        // The rules are tried in order, so the first one that matches wins.
        assert_eq!(
            starting_message("Loading required package: x; Listening on 1").as_deref(),
            Some("R server listening, loading app...")
        );
        // The text after the last "Loading required package:" is kept.
        assert_eq!(
            starting_message("x Loading required package: a Loading required package:  b")
                .as_deref(),
            Some("Loading package: b")
        );
        // Without the colon, the whole line is kept.
        assert_eq!(
            starting_message("Loading required package").as_deref(),
            Some("Loading package: Loading required package")
        );
        // "font" must come after "downloading", in any case.
        assert_eq!(
            starting_message("downloading fonts").as_deref(),
            Some("downloading fonts")
        );
        assert_eq!(starting_message("Font downloading"), None);
        assert_eq!(
            starting_message("Attaching package: ‘a’ and 'b'").as_deref(),
            Some("Attaching: a and b")
        );
        assert_eq!(starting_message(""), None);
    }

    #[test]
    fn version_folder_names() {
        for name in ["4.6", "4.6.2", "10.1-arm64", "4.5abc"] {
            assert!(starts_with_version(name), "{name}");
        }
        for name in ["Current", "devel", "4", "4.", ".4", "v4.6", "4x.6", ""] {
            assert!(!starts_with_version(name), "{name}");
        }
    }

    #[test]
    fn candidates_mac_layout() {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path();
        let versions_dir = t.join("Versions");
        let rscript = ["Resources", "bin", "Rscript"];
        for version in ["4.5", "4.6", "Current"] {
            touch(&under(&versions_dir.join(version), &rscript));
        }
        std::fs::create_dir_all(under(&versions_dir, &["4.4", "Resources", "bin"])).unwrap();
        let homebrew = under(t, &["opt", "homebrew", "bin", "Rscript"]);
        touch(&homebrew);
        let roots = SearchRoots {
            mac_versions_dir: versions_dir.clone(),
            mac_fixed: vec![
                homebrew.clone(),
                under(t, &["usr", "local", "bin", "Rscript"]),
            ],
            ..missing_roots(t)
        };

        assert_eq!(
            r_candidates(Os::Mac, &roots),
            vec![
                Candidate {
                    version: "4.6".into(),
                    path: under(&versions_dir.join("4.6"), &rscript)
                },
                Candidate {
                    version: "4.5".into(),
                    path: under(&versions_dir.join("4.5"), &rscript)
                },
                Candidate {
                    version: "0.0.0".into(),
                    path: homebrew
                },
            ]
        );
    }

    #[test]
    fn mac_fixed_paths_already_listed_are_skipped() {
        let tmp = tempfile::tempdir().unwrap();
        let versions_dir = tmp.path().join("Versions");
        let r46 = under(&versions_dir, &["4.6", "Resources", "bin", "Rscript"]);
        touch(&r46);
        let roots = SearchRoots {
            mac_versions_dir: versions_dir,
            mac_fixed: vec![r46.clone()],
            ..missing_roots(tmp.path())
        };
        let found = r_candidates(Os::Mac, &roots);
        assert_eq!(versions(&found), ["4.6"]);
        assert_eq!(found[0].path, r46);
    }

    #[test]
    fn candidates_windows_layout() {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path();
        let program_files = under(t, &["Program Files", "R"]);
        let program_files_x86 = under(t, &["Program Files (x86)", "R"]);
        let r462 = under(&program_files, &["R-4.6.2", "bin", "Rscript.exe"]);
        let r431 = under(&program_files_x86, &["R-4.3.1", "bin", "Rscript.exe"]);
        touch(&r462);
        touch(&r431);
        touch(&under(&program_files, &["notR", "bin", "Rscript.exe"]));
        touch(&under(&program_files, &["R-4.7.0", "bin", "Rscript"]));
        let roots = SearchRoots {
            windows_r_dirs: vec![program_files, program_files_x86],
            ..missing_roots(t)
        };

        assert_eq!(
            r_candidates(Os::Windows, &roots),
            vec![
                Candidate {
                    version: "4.6.2".into(),
                    path: r462
                },
                Candidate {
                    version: "4.3.1".into(),
                    path: r431
                },
            ]
        );
    }

    #[test]
    fn candidates_linux_layout() {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path();
        let opt_r = under(t, &["opt", "R"]);
        let r462 = under(&opt_r, &["4.6.2", "bin", "Rscript"]);
        touch(&r462);
        touch(&under(&opt_r, &["devel", "bin", "Rscript"]));
        let usr_bin = under(t, &["usr", "bin", "Rscript"]);
        touch(&usr_bin);
        let roots = SearchRoots {
            linux_opt_r: opt_r,
            linux_fixed: vec![
                usr_bin.clone(),
                under(t, &["usr", "local", "bin", "Rscript"]),
            ],
            ..missing_roots(t)
        };

        assert_eq!(
            r_candidates(Os::Linux, &roots),
            vec![
                Candidate {
                    version: "4.6.2".into(),
                    path: r462
                },
                Candidate {
                    version: "0.0.0".into(),
                    path: usr_bin
                },
            ]
        );
    }

    #[test]
    fn candidates_sort_newest_first_and_keep_ties_in_name_order() {
        let tmp = tempfile::tempdir().unwrap();
        let opt_r = tmp.path().join("R");
        // "4.5-arm64" sorts as 4.5; shinyelectron reads it as 4.0.
        for version in ["4.10", "4.5-arm64", "4.9", "4.0", "4.0.0"] {
            touch(&under(&opt_r, &[version, "bin", "Rscript"]));
        }
        let roots = SearchRoots {
            linux_opt_r: opt_r,
            ..missing_roots(tmp.path())
        };
        assert_eq!(
            versions(&r_candidates(Os::Linux, &roots)),
            ["4.10", "4.9", "4.5-arm64", "4.0", "4.0.0"]
        );
    }

    #[test]
    fn leading_versions() {
        assert_eq!(leading_version("4.5-arm64"), "4.5");
        assert_eq!(leading_version("4.10-x86_64"), "4.10");
        assert_eq!(leading_version("4.6.2"), "4.6.2");
        assert_eq!(leading_version("4.5abc"), "4.5");
        assert_eq!(leading_version("0.0.0"), "0.0.0");
    }

    /// CRAN's arm64 builds of R 4.1 to 4.4 install into `<x.y>-arm64`.
    #[test]
    fn the_newest_cran_arm64_r_comes_first() {
        let tmp = tempfile::tempdir().unwrap();
        let versions_dir = tmp.path().join("Versions");
        let rscript = ["Resources", "bin", "Rscript"];
        for version in ["4.3-arm64", "4.4-arm64", "4.5-arm64"] {
            touch(&under(&versions_dir.join(version), &rscript));
        }
        let roots = SearchRoots {
            mac_versions_dir: versions_dir.clone(),
            ..missing_roots(tmp.path())
        };
        let found = r_candidates(Os::Mac, &roots);
        assert_eq!(versions(&found), ["4.5-arm64", "4.4-arm64", "4.3-arm64"]);
        assert_eq!(
            found[0].path,
            under(&versions_dir.join("4.5-arm64"), &rscript)
        );
    }

    /// `R.framework/Resources` links to `Versions/Current/Resources`, and
    /// `Current` to the version folder.
    #[cfg(unix)]
    #[test]
    fn mac_fixed_paths_that_link_to_a_listed_r_are_skipped() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let framework = tmp.path().join("R.framework");
        let versions_dir = framework.join("Versions");
        let r46 = under(&versions_dir, &["4.6-arm64", "Resources", "bin", "Rscript"]);
        touch(&r46);
        symlink("4.6-arm64", versions_dir.join("Current")).unwrap();
        symlink("Versions/Current/Resources", framework.join("Resources")).unwrap();
        let usr_local = under(tmp.path(), &["usr", "local", "bin"]);
        std::fs::create_dir_all(&usr_local).unwrap();
        let fixed = under(&framework, &["Resources", "bin", "Rscript"]);
        symlink(&fixed, usr_local.join("Rscript")).unwrap();
        let roots = SearchRoots {
            mac_versions_dir: versions_dir,
            mac_fixed: vec![fixed, usr_local.join("Rscript")],
            ..missing_roots(tmp.path())
        };
        let found = r_candidates(Os::Mac, &roots);
        assert_eq!(versions(&found), ["4.6-arm64"]);
        assert_eq!(found[0].path, r46);
    }

    #[test]
    fn folders_that_cannot_be_read_are_skipped() {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path();
        for os in [Os::Windows, Os::Mac, Os::Linux] {
            assert!(r_candidates(os, &missing_roots(t)).is_empty(), "{os:?}");
        }
        // A file where a folder should be.
        let file = t.join("a-file");
        touch(&file);
        let roots = SearchRoots {
            windows_r_dirs: vec![file.clone()],
            mac_versions_dir: file.clone(),
            linux_opt_r: file,
            ..missing_roots(t)
        };
        for os in [Os::Windows, Os::Mac, Os::Linux] {
            assert!(r_candidates(os, &roots).is_empty(), "{os:?}");
        }
    }
}
