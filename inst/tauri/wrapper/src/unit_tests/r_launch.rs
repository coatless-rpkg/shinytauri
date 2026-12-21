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
    assert_eq!(silent(&ToolEnd::Canceled), None);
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
        starting_message("x Loading required package: a Loading required package:  b").as_deref(),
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
