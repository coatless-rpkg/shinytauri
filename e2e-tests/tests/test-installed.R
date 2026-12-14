testthat::local_edition(3)
source("../smoke-lib.R")
source("../installed-lib.R")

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
  cat("[t] [INFO] Version: 1.1.0\n[t] [ERROR] AutoUpd",
      file = file.path(logs, "app-2026-12-15.log"))
  cat("[t] [INFO] App starting\r\n[t] [INFO] Version: 1.0.0\r\n",
      file = file.path(logs, "app-2026-12-14.log"))
  cat("[t] [INFO] Version: 9.9.9\n", file = file.path(other, "app-2026-12-14.log"))
  lines <- app_log(home)
  expect_equal(log_text(lines), c("App starting", "Version: 1.0.0", "Version: 1.1.0"))
  expect_equal(log_versions(lines), c("1.0.0", "1.1.0"))
  expect_equal(log_versions(app_log(home, from = 2L)), "1.1.0")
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
