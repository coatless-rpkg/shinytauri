testthat::local_edition(3)
source("../smoke-lib.R")
source("../installed-lib.R")

# Writes `text` as it is, also on Windows.
write_text <- function(text, file) writeBin(charToRaw(text), file)

test_that("script_args reads values and flags over the defaults", {
  defaults <- list(out = "out", sign = FALSE, timeout = 300)
  expect_equal(script_args(character(), defaults), defaults)
  expect_equal(script_args(c("--sign", "--timeout", "60", "--out", "x"), defaults),
               list(out = "x", sign = TRUE, timeout = 60))
  expect_error(script_args("--other", defaults), "Unknown option: --other")
  expect_error(script_args("out", defaults), "Unknown option: out")
  expect_error(script_args("--out", defaults), "--out needs a value")
  expect_error(script_args(c("--timeout", "soon"), defaults), "number of seconds")
  expect_error(script_args(c("--timeout", "0"), defaults), "number of seconds")
})

test_that("check reports and returns whether the body passed", {
  summary <- withr::local_tempfile()
  withr::local_envvar(GITHUB_STEP_SUMMARY = summary)
  seen <- new.env()
  expect_output(passed <- check("a", function() TRUE), "^SMOKE PASS a$")
  expect_true(passed)
  expect_output(
    passed <- check("b", function() stop("no file"),
                    after = function(problem) assign("problem", problem, seen)),
    "^SMOKE FAIL b: no file$"
  )
  expect_false(passed)
  expect_equal(seen$problem, "no file")
  expect_equal(readLines(summary), c("SMOKE PASS a", "SMOKE FAIL b: no file"))
})

test_that("a check that cannot explain its failure still reports it", {
  withr::local_envvar(GITHUB_STEP_SUMMARY = "")
  expect_output(
    passed <- check("a", function() stop("no file"), after = function(problem) stop("no log")),
    "SMOKE after it: no log\nSMOKE FAIL a: no file"
  )
  expect_false(passed)
})

test_that("try_each, all_of and must_match report every problem at once", {
  expect_no_error(try_each(1:3, function(n) stop_unless(n > 0, "negative")))
  expect_error(try_each(1:3, function(n) stop_unless(n == 2, paste("not", n))),
               "^not 1\n    not 3$")
  expect_error(all_of(function() stop("a"), function() 1, function() stop("b")),
               "^a\n    b$")
  expect_no_error(must_match(list(a = "1", b = "2", c = "3"), list(a = "1", b = "2")))
  expect_error(must_match(list(a = "1"), list(a = "2", b = "3")),
               "^a is '1', not '2'\n    b is '', not '3'$")
})

test_that("first_that_works goes on only after a failure", {
  withr::local_envvar(GITHUB_STEP_SUMMARY = "")
  expect_output(
    built <- first_that_works(list(signed = function() stop("no key"),
                                   plain = function() "app",
                                   smaller = function() "other")),
    "SMOKE FAIL signed: no key\nSMOKE PASS plain$"
  )
  expect_equal(built, list(passed = c(FALSE, TRUE), value = "app"))
  expect_output(built <- first_that_works(list(plain = function() stop("no"))))
  expect_equal(built, list(passed = FALSE, value = NULL))
})

test_that("wait_for returns the first result, and stops at the limit", {
  expect_equal(wait_for("It", function() 0L, 5), 0L)
  expect_error(wait_for("It", function() FALSE, 0), "It not within 0 s")
  expect_error(wait_for("It", function() NULL, 0), "It not within 0 s")
})

test_that("app_log reads the app's ended lines in order, and log_text their text", {
  home <- withr::local_tempdir()
  logs <- file.path(home, ".shinytauri", "apps", TEST_SLUG, "logs")
  other <- file.path(home, ".shinytauri", "apps", "other", "logs")
  dir.create(logs, recursive = TRUE)
  dir.create(other, recursive = TRUE)
  expect_equal(app_log(home), character())
  write_text("[t] [INFO] Version: 1.1.0\n[t] [ERROR] AutoUpd",
             file.path(logs, "app-2026-12-15.log"))
  write_text("[t] [INFO] App starting\r\n[t] [INFO] Version: 1.0.0\r\n",
             file.path(logs, "app-2026-12-14.log"))
  write_text("[t] [INFO] Version: 9.9.9\n", file.path(other, "app-2026-12-14.log"))
  lines <- app_log(home)
  expect_equal(log_text(lines), c("App starting", "Version: 1.0.0", "Version: 1.1.0"))
  expect_equal(log_versions(lines), c("1.0.0", "1.1.0"))
  expect_equal(log_versions(app_log(home, from = 2L)), "1.1.0")
})

# An app for start_as(): a script that writes the log and prints, like the app.
local_app <- function(script, limit, env = parent.frame()) {
  place <- withr::local_tempdir(.local_envir = env)
  program <- file.path(place, "app")
  writeLines(c("#!/bin/sh",
               sprintf('logs="$HOME/.shinytauri/apps/%s/logs"', TEST_SLUG),
               'mkdir -p "$logs"',
               'log() { echo "[t] [INFO] $1" >> "$logs/app-2026-12-14.log"; }',
               script), program)
  Sys.chmod(program, "0755")
  list(os = "mac", home = file.path(place, "home"), program = program,
       output = file.path(place, "app.out"), limit = limit)
}
PAGE_LINE <- "[shinytauri] mark page_finished 90ms http://127.0.0.1:3838/"

test_that("start_as wants the server and then the app's page", {
  skip_on_os("windows")
  copy <- local_app(c('log "Version: 1.0.0"', 'log "Server ready on port 3838"',
                      paste0("echo '", PAGE_LINE, "'"), "exec sleep 10"), limit = 60)
  expect_no_error(start_as(copy, "1.0.0"))
  # The page of an earlier start does not count for a later one.
  writeLines(sub("^echo .*$", "echo no page", readLines(copy$program)), copy$program)
  copy$limit <- 0.5
  expect_error(start_as(copy, "1.0.0"), "The app's page in the window not within")
  expect_error(start_as(copy, "1.1.0"), "Version: 1.*not within")
})

test_that("only a start with libraries gives the app this R's libraries", {
  skip_on_os("windows")
  withr::local_envvar(R_LIBS = NA, R_LIBS_USER = "user-lib", R_LIBS_SITE = "site-lib")
  copy <- local_app('echo "${R_LIBS-unset}|$R_LIBS_USER|$R_LIBS_SITE"', limit = 60)
  seen <- function(libraries) {
    mark <- start_app(copy, libraries = libraries)
    mark$process$wait(10000)
    strsplit(utils::tail(readLines(copy$output), 1L), "|", fixed = TRUE)[[1]]
  }
  expect_equal(seen(TRUE), c(paste(.libPaths(), collapse = .Platform$path.sep),
                             "user-lib", "site-lib"))
  # A bundled app has a library of its own, and must find its packages there.
  # R reads the other libraries from these three, so each names an empty folder.
  without <- seen(FALSE)
  expect_equal(without[[2]], without[[1]])
  expect_equal(without[[3]], without[[1]])
  expect_true(dir.exists(without[[1]]))
  expect_length(list.files(without[[1]], all.files = TRUE, no.. = TRUE), 0L)
})

test_that("start_as does not wait for an app that has ended", {
  skip_on_os("windows")
  copy <- local_app(c('log "Version: 1.0.0"', "exit 3"), limit = 60)
  expect_error(start_as(copy, "1.0.0"), "The app ended with status 3")
})

test_that("last_page reads only the last start", {
  start <- "[shinytauri] mark main_start 0ms 1"
  launcher <- "[shinytauri] mark page_finished 9ms tauri://localhost/lifecycle.html"
  expect_null(last_page(c(start, PAGE_LINE), 2L))
  expect_null(last_page(c(start, PAGE_LINE, start, launcher), 2L))
  expect_equal(last_page(c(start, PAGE_LINE, start, launcher, PAGE_LINE), 2L),
               "http://127.0.0.1:3838/")
})

test_that("an installer that fails says how, with the log that it wrote", {
  skip_on_os("windows")
  dir <- withr::local_tempdir()
  script <- file.path(dir, "setup")
  writeLines(c("#!/bin/sh", "echo no space", "exit $1"), script)
  Sys.chmod(script, "0755")
  expect_output(expect_equal(run_installer(script, "0"), 0L), "setup 0 ended with status 0")
  expect_output(expect_equal(run_installer(script, "10", accept = c(0L, 10L)), 10L))
  expect_output(expect_error(run_installer(script, "2"), "status 2\n    no space"))
  log <- file.path(dir, "setup.log")
  expect_output(expect_error(run_installer(script, "2", log = log), "There is no"))
  writeLines(c("Action start", "Value INSTALLDIR = C:\\other"), log)
  expect_output(expect_error(run_installer(script, "2", log = log), "INSTALLDIR = C:"))
})

test_that("an installer that writes UTF-16, as msiexec does, is run and read", {
  skip_on_os("windows")
  script <- withr::local_tempfile()
  writeLines(c("#!/bin/sh", "printf 'N\\000o\\000t\\000 \\000h\\000e\\000r\\000e\\000'", "exit $1"), script)
  Sys.chmod(script, "0755")
  expect_output(expect_equal(run_installer(script, "69", accept = 69L), 69L))
  expect_output(expect_error(run_installer(script, "2"), "status 2\n    Not here"))
})

test_that("read_log reads UTF-16 and UTF-8, and log_extract what matters", {
  file <- withr::local_tempfile()
  text <- "Error 1603\r\n\u00fcber\r\n"
  writeBin(c(as.raw(c(0xff, 0xfe)), iconv(text, "UTF-8", "UTF-16LE", toRaw = TRUE)[[1]]), file)
  expect_equal(read_log(file), c("Error 1603", "\u00fcber"))
  writeBin(charToRaw(enc2utf8(text)), file)
  expect_equal(read_log(file), c("Error 1603", "\u00fcber"))
  lines <- as.character(1:100)
  lines[[50]] <- "Action ended: InstallFinalize. Return value 3."
  expect_equal(log_extract(lines, last = 2), c("48", "49", lines[[50]], "99", "100"))
  expect_equal(log_extract(character()), character())
})

test_that("show_lines prints lines, that there are none, or why not", {
  expect_output(show_lines("the log", strrep("a", 900)),
                paste0("SMOKE the log:\n    ", strrep("a", 500), "..."), fixed = TRUE)
  expect_output(show_lines("the log", c("a", "b")), "SMOKE the log:\n    a\n    b")
  expect_output(show_lines("the log", character()), "(nothing)", fixed = TRUE)
  expect_output(show_lines("the log", stop("no file")), "not known: no file")
})

test_that("app_copy says where each installer puts the app", {
  copy <- app_copy("project", "app", "/tmp/a", "/tmp/out", "mac", 5)
  expect_equal(copy$program, paste0("/tmp/a/", TEST_NAME, ".app/Contents/MacOS/", TEST_SLUG))
  expect_equal(copy$output, "/tmp/out/app.out")
  expect_equal(copy$home, "/tmp/a/home")
  expect_equal(app_copy("project", "deb", "/tmp/a", "/tmp/out", "linux", 5)$program,
               paste0("/usr/bin/", TEST_SLUG))
  place <- withr::local_tempdir()
  withr::local_envvar(LOCALAPPDATA = place, USERPROFILE = "C:/home")
  copy <- app_copy("project", "nsis", "/tmp/a", "/tmp/out", "win", 5)
  expect_true(endsWith(copy$program, paste0("\\", TEST_NAME, "\\", TEST_SLUG, ".exe")))
  expect_equal(copy$home, "C:/home")
})

test_that("program_pids finds the program and not what names it", {
  lines <- c("  101 /tmp/a/Test App.app/Contents/MacOS/test-app",
             "  102 /tmp/a/Test App.app/Contents/MacOS/test-app --flag",
             "  103 Rscript -e /tmp/a/Test App.app/Contents/MacOS/test-app",
             "  104 /tmp/b/Test App.app/Contents/MacOS/test-app")
  expect_equal(program_pids(lines, "/tmp/a/Test App.app/Contents/MacOS/test-app"),
               c(101L, 102L))
  expect_equal(program_pids(lines, "/tmp/c"), integer())
})

test_that("dist_file wants exactly one file", {
  project <- withr::local_tempdir()
  dir.create(file.path(project, "dist"))
  file.create(file.path(project, "dist", c("a.deb", "b.rpm", "c.rpm")))
  expect_equal(basename(dist_file(project, ".deb")), "a.deb")
  expect_error(dist_file(project, ".rpm"), "2 files")
  expect_error(dist_file(project, ".msi"), "0 files")
})

test_that("a signer's public part is kept beside the builds", {
  dir <- withr::local_tempdir()
  expect_null(read_signer(dir))
  public <- withr::local_tempfile(lines = "key")
  write_signer(list(id = "AB12", public = public, env = c(SECRET = "x")), dir)
  expect_equal(read_signer(dir), list(id = "AB12", public = file.path(dir, "signer.pub")))
  expect_false(any(grepl("SECRET|x", readLines(file.path(dir, "signer.json")))))
})

test_that("appimage_sections takes the sections out of the bytes", {
  headers <- c(
    "Section Headers:",
    "  [Nr] Name         Type      Address          Off    Size   ES Flg Lk Inf Al",
    "  [ 9] .sha256_sig  PROGBITS  0000000000000000 000004 000003 00   A  0   0  1",
    "  [10] .sig_key     PROGBITS  0000000000000000 00000a 000002 00   A  0   0  1"
  )
  parts <- appimage_sections(as.raw(1:16), headers, c(".sha256_sig", ".sig_key"))
  expect_equal(parts$content, list(.sha256_sig = as.raw(5:7), .sig_key = as.raw(11:12)))
  expect_equal(parts$bytes, as.raw(c(1:4, 0, 0, 0, 8:10, 0, 0, 13:16)))
  expect_error(appimage_sections(as.raw(1), headers, ".other"), "no section .other")
})

test_that("an AppImage's signature is checked with gpg", {
  skip_on_os("windows")
  skip_if(Sys.which("gpgv") == "" || Sys.which("sha256sum") == "", "no gpg or sha256sum")
  # The path of gpg's socket has a limit of about 100 characters.
  root <- tempfile("g", tmpdir = "/tmp")
  dir.create(root)
  withr::defer(unlink(root, recursive = TRUE))
  signer <- make_signer("linux", file.path(root, "s"))
  withr::defer(processx::run("gpgconf", c("--homedir", file.path(root, "s"), "--kill", "all"),
                             error_on_status = FALSE))
  expect_match(signer$id, "^[0-9A-F]{40}$")
  expect_match(signer$env[["TAURI_SIGNING_RPM_KEY"]], "BEGIN PGP PRIVATE KEY BLOCK")

  # An AppImage signs the SHA-256 of itself, as text, before it holds the
  # signature. This readelf says where the two sections are.
  writeLines(c("#!/bin/sh",
               "echo ' [ 9] .sha256_sig PROGBITS 0000 000010 000800 00 A 0 0 1'",
               "echo ' [10] .sig_key    PROGBITS 0000 000810 000800 00 A 0 0 1'"),
             file.path(root, "readelf"))
  Sys.chmod(file.path(root, "readelf"), "0755")
  withr::local_path(root)
  image <- file.path(root, "app.AppImage")
  bytes <- c(as.raw(rep(7, 16)), raw(4096), as.raw(1:200))
  writeBin(bytes, image)
  expect_error(expect_signed(image, signer, "linux"), "not signed")
  digest <- file.path(root, "digest")
  cat(sub(" .*$", "", run_tool("sha256sum", image)), file = digest, sep = "")
  run_tool("gpg", c("--batch", "--pinentry-mode", "loopback", "--passphrase",
                    TEST_PASSWORD, "--armor", "--detach-sign", digest),
           env = c("current", signer$env))
  signature <- readBin(paste0(digest, ".asc"), "raw", 2048)
  bytes[16 + seq_along(signature)] <- signature
  writeBin(bytes, image)
  expect_no_error(expect_signed(image, signer, "linux"))

  bytes[[length(bytes)]] <- as.raw(0)
  writeBin(bytes, image)
  expect_error(expect_signed(image, signer, "linux"), "gpgv ended with status 1")
})
