# The signing settings and credentials: what resolve_signing() accepts, what
# reaches tauri.conf.json and the Tauri CLI, and what must never be shown.

signed_config <- function(mac = NULL, win = NULL, linux = NULL, ...) {
  list(signing = list(sign = TRUE, mac = mac, win = win, linux = linux), ...)
}

# A file that looks like a certificate.
local_certificate <- function(env = parent.frame()) {
  path <- withr::local_tempfile(fileext = ".p12", .local_envir = env)
  writeBin(jsonlite::base64_dec(fake_certificate()), path)
  path
}

build_call <- function(rec) {
  Filter(function(call) call$args[[1]] == "build", rec$calls)[[1]]
}

test_that("SHINYTAURI_DEFAULTS contains signing defaults", {
  signing <- SHINYTAURI_DEFAULTS$signing
  expect_false(signing$sign)
  expect_null(signing$mac$identity)
  expect_null(signing$mac$team_id)
  expect_false(signing$mac$notarize)
  expect_null(signing$win$certificate_file)
  expect_null(signing$win$certificate_thumbprint)
  expect_null(signing$win$sign_command)
  expect_equal(signing$win$timestamp_url, "http://timestamp.digicert.com")
  expect_false(signing$linux$gpg_sign)
})

test_that("default_config includes signing section", {
  cfg <- default_config()
  expect_true("signing" %in% names(cfg))
  expect_false(cfg$signing$sign)
})

test_that("the new Windows settings are known keys, a command as a list included", {
  app <- withr::local_tempdir()
  yaml::write_yaml(list(signing = list(win = list(
    certificate_thumbprint = strrep("ab", 20),
    timestamp_url = "http://time.example",
    sign_command = list(cmd = "mysigner", args = c("sign", "%1"))
  ))), file.path(app, "_shinytauri.yml"))
  config <- read_config(app)
  expect_equal(config$signing$win$timestamp_url, "http://time.example")
  expect_equal(config$signing$win$sign_command$cmd, "mysigner")
})

# --- The environment of the Tauri CLI ---

test_that("looking for a file never shows a value that is a key", {
  dir <- withr::local_tempdir()
  file <- file.path(dir, "cert.p12")
  file.create(file)
  expect_true(names_a_file(file))
  for (value in list(dir, file.path(dir, "none"), strrep("k", 300), strrep("k", 5000),
                     NULL, "", NA_character_, 1)) {
    expect_silent(found <- names_a_file(value))
    expect_false(found)
  }
})

test_that("the CLI gets this session's environment without the signing variables", {
  local_signing_env(APPLE_CERTIFICATE = "abc", APPLE_ID = "me@example.com", SIGN = "1",
                    CSC_LINK = "/x.p12", TAURI_SIGNING_RPM_KEY = "key")
  withr::local_envvar(SHINYTAURI_TEST_KEPT = "a = b\nc", CARGO_TARGET_DIR = "/old")
  env <- tauri_cli_env(c("current", PATH = "/tools", CARGO_TARGET_DIR = "/new"), c(CI = "true"))

  expect_false(any(SIGNING_ENV_VARS %in% names(env)))
  expect_equal(env[["SHINYTAURI_TEST_KEPT"]], "a = b\nc")
  expect_equal(env[["PATH"]], "/tools")
  expect_equal(env[["CARGO_TARGET_DIR"]], "/new")
  expect_equal(env[["CI"]], "true")
  expect_false(anyDuplicated(names(env)) > 0)
  expect_false("current" %in% env)
  expect_equal(tauri_cli_env(NULL, c(SIGN = "1"))[["SIGN"]], "1")
})

test_that("a secret in the CLI's environment turns its debug output off", {
  local_signing_env()
  withr::local_envvar(TAURI_CLI_VERBOSITY = "2", RUST_LOG = "tauri_bundler=debug")
  plain <- tauri_cli_env(values = c(CI = "true"))
  expect_equal(plain[["TAURI_CLI_VERBOSITY"]], "2")
  expect_equal(plain[["RUST_LOG"]], "tauri_bundler=debug")

  secret <- tauri_cli_env(values = c(APPLE_PASSWORD = "hunter2"))
  expect_equal(secret[["TAURI_CLI_VERBOSITY"]], "0")
  expect_false("RUST_LOG" %in% names(secret))

  withr::local_envvar(AZURE_CLIENT_SECRET = "for a sign command")
  expect_equal(tauri_cli_env()[["TAURI_CLI_VERBOSITY"]], "0")
})

test_that("the CLI really runs with that environment", {
  skip_on_os("windows")
  local_signing_env(APPLE_CERTIFICATE = "left over")
  out <- processx::run("env", env = tauri_cli_env(values = c(CI = "true")))$stdout
  expect_match(out, "(^|\n)CI=true\n")
  expect_no_match(out, "APPLE_CERTIFICATE", fixed = TRUE)
})

# --- Hiding secrets ---

test_that("mask_secrets hides every known secret, and each line of a long one", {
  cert <- local_certificate()
  local_signing_env(
    CSC_KEY_PASSWORD = "hunter2", APPLE_PASSWORD = "hunter2-longer",
    TAURI_SIGNING_RPM_KEY = "-----BEGIN KEY-----\nabcdef\n-----END KEY-----",
    CSC_LINK = cert, APPLE_ID = "me@example.com"
  )
  expect_equal(mask_secrets(c("-P hunter2", "pw hunter2-longer!", "line abcdef")),
               c("-P ****", "pw ****!", "line ****"))
  # A path and an Apple ID are no secrets, and a message may name them.
  expect_equal(mask_secrets(cert), cert)
  expect_equal(mask_secrets("me@example.com"), "me@example.com")
  expect_length(mask_secrets(NULL), 0)

  local_signing_env(CSC_LINK = fake_certificate())
  expect_equal(mask_secrets(paste("read", fake_certificate())), "read ****")
})

test_that("the text of a key is never shown, however long its lines are", {
  # No file name has over 255 bytes, and a file function that is given one can
  # stop and show it. A path with a ~ gets longer than it looks.
  key <- paste0("-----BEGIN PRIVATE KEY-----", strrep("Ab9", 100), "\n-----END PRIVATE KEY-----")
  for (value in c(key, strrep("Ab9", 100), strrep("Ab9", 2000), paste0("~/", strrep("Ab9", 340)))) {
    expect_silent(found <- names_a_file(value))
    expect_false(found)
  }

  local_signing_env(TAURI_SIGNING_RPM_KEY = key, CSC_LINK = strrep("Ab9", 100))
  expect_silent(masked <- mask_secrets(c("rpm failed", key, strrep("Ab9", 100))))
  expect_equal(masked, c("rpm failed", "****", "****"))

  # A key in a variable that wants an ID is not taken for one.
  for (value in c(key, strrep("Ab9", 60))) {
    for (var in c("APPLE_API_KEY", "APPLE_API_KEY_ID", "APPLE_API_KEY_PATH")) {
      local_signing_env(APPLE_API_ISSUER = "issuer", APPLE_API_KEY_PATH = local_certificate())
      do.call(withr::local_envvar, stats::setNames(list(value), var))
      warning <- expect_warning(env <- notary_credentials(list()),
                                class = "shinytauri_signing_notarize_incomplete")
      expect_length(env, 0)
      expect_no_match(conditionMessage(warning), "Ab9Ab9", fixed = TRUE)
    }
    local_host("linux", "x64")
    local_signing_env(GPG_KEY = value)
    err <- expect_error(
      resolve_signing(signed_config(linux = list(gpg_sign = TRUE)), "linux"),
      class = "shinytauri_signing_gpg_key_missing"
    )
    expect_no_match(conditionMessage(err), "Ab9Ab9", fixed = TRUE)
  }
})

test_that("a failed CLI run shows its output without the secrets", {
  local_signing_env(APPLE_PASSWORD = "hunter2")
  mockery::stub(run_tauri_cli, "processx::run", function(...) {
    list(status = 1L, stdout = "", stderr = "failed: notarytool --password hunter2")
  })
  err <- expect_error(run_tauri_cli("cargo-tauri", "build", tempdir(), verbose = FALSE),
                      class = "shinytauri_tauri_cli_failed")
  expect_match(conditionMessage(err), "--password ****", fixed = TRUE)
  expect_no_match(conditionMessage(err), "hunter2", fixed = TRUE)
})

# --- The certificate ---

test_that("a certificate comes from the first variable set, as a path or as base64", {
  vars <- c(FIRST = "FIRST_PASSWORD", SECOND = "SECOND_PASSWORD")
  withr::local_envvar(FIRST = NA, FIRST_PASSWORD = NA, SECOND = NA, SECOND_PASSWORD = "two\n")
  expect_null(signing_certificate(vars))

  path <- local_certificate()
  withr::local_envvar(SECOND = path)
  found <- signing_certificate(vars)
  expect_equal(found$var, "SECOND")
  expect_same_path(found$path, path)
  # A line break at the end is a copying slip.
  expect_equal(found$password, "two")

  # Base64 text is often broken into lines.
  text <- gsub("(.{64})", "\\1\n", fake_certificate())
  withr::local_envvar(FIRST = text)
  found <- signing_certificate(vars)
  expect_equal(found$var, "FIRST")
  expect_null(found$path)
  expect_equal(found$bytes, jsonlite::base64_dec(fake_certificate()))
  expect_equal(found$password, "")
})

test_that("a certificate that is neither a file nor base64 stops without showing it", {
  for (value in c("https://example.com/cert.p12", "/no/such/cert.p12", "bm90IGEgY2VydA==",
                  strrep("not base64!", 1000))) {
    withr::local_envvar(FIRST = value)
    err <- expect_error(expect_no_warning(signing_certificate(c(FIRST = "PASSWORD"))),
                        class = "shinytauri_signing_certificate_unreadable")
    expect_match(conditionMessage(err), "FIRST", fixed = TRUE)
    expect_no_match(conditionMessage(err), value, fixed = TRUE)
  }
})

# --- Windows ---

test_that("a Windows build without a certificate stops", {
  local_host("mac")
  local_signing_env()
  err <- expect_error(validate_signing_config(signed_config(), platform = "win"),
                      class = "shinytauri_signing_certificate_missing")
  for (name in c("WIN_CSC_LINK", "certificate_file", "certificate_thumbprint", "sign_command")) {
    expect_match(conditionMessage(err), name, fixed = TRUE)
  }
  expect_silent(validate_signing_config(signed_config(), platform = "win", sign = FALSE))
})

test_that("a certificate file is signed by the script, with the password in the environment", {
  local_host("mac")
  cert <- local_certificate()
  local_signing_env(WIN_CSC_KEY_PASSWORD = "hunter2", CSC_KEY_PASSWORD = "other")
  signing <- resolve_signing(signed_config(win = list(certificate_file = cert)), "win")

  command <- signing$conf$windows$signCommand
  expect_equal(command$cmd, "powershell")
  expect_equal(utils::tail(as.character(command$args), 3), c("-File", "sign-windows.ps1", "%1"))
  expect_equal(signing$env[["SHINYTAURI_SIGN_PASSWORD"]], "hunter2")
  expect_same_path(signing$env[["SHINYTAURI_SIGN_CERTIFICATE"]], cert)
  expect_equal(signing$env[["SHINYTAURI_SIGN_TIMESTAMP_URL"]], "http://timestamp.digicert.com")
})

test_that("the Windows certificate and its password fall back to the other variables", {
  local_host("mac")
  cert <- local_certificate()
  # GitHub Actions gives a missing secret as an empty text.
  for (empty in c(NA, "")) {
    local_signing_env(WIN_CSC_LINK = empty, CSC_LINK = cert,
                      WIN_CSC_KEY_PASSWORD = empty, CSC_KEY_PASSWORD = "hunter2")
    signing <- resolve_signing(signed_config(), "win")
    expect_equal(signing$certificate$var, "CSC_LINK")
    expect_equal(signing$env[["SHINYTAURI_SIGN_PASSWORD"]], "hunter2")
  }
  local_signing_env(WIN_CSC_LINK = cert, CSC_LINK = "/not/this/one.pfx", CSC_KEY_PASSWORD = "x")
  expect_equal(resolve_signing(signed_config(), "win")$certificate$var, "WIN_CSC_LINK")

  local_signing_env(WIN_CSC_LINK = cert)
  expect_warning(resolve_signing(signed_config(), "win"),
                 class = "shinytauri_signing_password_missing")
})

test_that("a missing Windows certificate file stops", {
  local_host("mac")
  local_signing_env(CSC_KEY_PASSWORD = "hunter2")
  config <- signed_config(win = list(certificate_file = "/no/such/cert.pfx"))
  expect_error(validate_signing_config(config, platform = "win"),
               class = "shinytauri_config_file_not_found")
})

test_that("the text of a certificate in place of its path stops without showing it", {
  local_host("mac")
  local_signing_env(CSC_KEY_PASSWORD = "hunter2")
  app <- withr::local_tempdir()
  for (text in c(strrep("MIIKab9/", 400), strrep("MIIKab9+", 160))) {
    yaml::write_yaml(list(signing = list(win = list(certificate_file = text))),
                     file.path(app, "_shinytauri.yml"))
    expect_no_warning(config <- resolve_config_paths(read_config(app), app))
    err <- expect_error(resolve_signing(config, "win"),
                        class = "shinytauri_signing_certificate_unreadable")
    expect_no_match(conditionMessage(err), "ab9", fixed = TRUE)
  }
})

test_that("a thumbprint goes to Tauri's own signing, with a timestamp", {
  local_host("mac")
  local_signing_env()
  windows <- function(win) resolve_signing(signed_config(win = win), "win")$conf$windows
  spaced <- paste0("\u200e", paste(rep("ab", 20), collapse = " "))
  expect_equal(windows(list(certificate_thumbprint = spaced)),
               list(certificateThumbprint = strrep("AB", 20),
                    timestampUrl = "http://timestamp.digicert.com", tsp = TRUE))
  expect_equal(windows(list(certificate_thumbprint = strrep("ab", 20),
                            timestamp_url = "http://time.example"))$timestampUrl,
               "http://time.example")
  for (bad in list("abc", 12, strrep("ab", 21))) {
    expect_error(windows(list(certificate_thumbprint = bad)),
                 class = "shinytauri_signing_thumbprint_invalid")
  }
})

test_that("a sign command is written as it is and comes first", {
  local_host("mac")
  local_signing_env(CSC_KEY_PASSWORD = "read by the command")
  command <- function(value) {
    win <- list(sign_command = value, certificate_thumbprint = strrep("ab", 20))
    resolve_signing(signed_config(win = win), "win")
  }
  expect_equal(command("mysigner sign %1")$conf$windows,
               list(signCommand = "mysigner sign %1"))
  # The command's own variables reach it.
  expect_equal(command("mysigner %1")$env[["CSC_KEY_PASSWORD"]], "read by the command")

  conf <- command(list(cmd = "my signer", args = "%1"))$conf
  out <- withr::local_tempdir()
  written <- jsonlite::read_json(write_tauri_conf(
    out, tauri_conf("Demo", "demo", "1.0.0", "com.example.demo", list(), "nsis", conf)
  ))
  expect_equal(written$bundle$windows$signCommand, list(cmd = "my signer", args = list("%1")))

  for (bad in list("mysigner", "mysigner '%1'", "%1", list(args = "%1"), list(cmd = "x"), TRUE)) {
    expect_error(command(bad), class = "shinytauri_signing_command_invalid")
  }
})

test_that("a Windows build needs signtool, unless it has a command of its own", {
  local_host("win", "x64")
  local_signing_env()
  local_mocked_bindings(find_signtool = function() NULL)
  thumbprint <- signed_config(win = list(certificate_thumbprint = strrep("ab", 20)))
  expect_error(resolve_signing(thumbprint, "win"), class = "shinytauri_signing_tool_missing")
  expect_no_error(resolve_signing(signed_config(win = list(sign_command = "s %1")), "win"))

  local_mocked_bindings(find_signtool = function() "C:/kits/signtool.exe")
  expect_equal(resolve_signing(thumbprint, "win")$env,
               c(TAURI_WINDOWS_SIGNTOOL_PATH = "C:/kits/signtool.exe"))
})

test_that("find_signtool looks at its variable, then in the newest SDK", {
  local_host("win", "x64")
  local_signing_env()
  kits <- withr::local_tempdir()
  for (version in c("10.0.9999.0", "10.0.22621.0", "10.0.30000.0")) {
    dir.create(file.path(kits, "bin", version, "x64"), recursive = TRUE)
  }
  tools <- file.path(kits, "bin", c("10.0.9999.0", "10.0.22621.0"), "x64", "signtool.exe")
  file.create(tools)
  local_mocked_bindings(run_command_safe = function(command, args, ...) {
    list(status = 0L, stderr = "",
         stdout = paste0("\r\nHKEY_LOCAL_MACHINE\\...\r\n    KitsRoot10    REG_SZ    ", kits, "/\r\n\r\n"))
  })
  expect_same_path(find_signtool(), tools[[2]])

  withr::local_envvar(TAURI_WINDOWS_SIGNTOOL_PATH = tools[[1]])
  expect_equal(find_signtool(), tools[[1]])
  withr::local_envvar(TAURI_WINDOWS_SIGNTOOL_PATH = "/no/such/signtool.exe")
  expect_null(find_signtool())

  withr::local_envvar(TAURI_WINDOWS_SIGNTOOL_PATH = NA)
  local_mocked_bindings(run_command_safe = function(...) list(status = 1L, stdout = "", stderr = ""))
  expect_null(find_signtool())
})

test_that("the Windows script signs without showing the password and tidies the store", {
  skip_on_cran()
  powershell <- Sys.which(if (.Platform$OS.type == "windows") "powershell" else "pwsh")
  skip_if(!nzchar(powershell), "PowerShell is not installed")
  dir <- withr::local_tempdir()

  # The store and the cmdlets that change it are stand-ins. The .pfx file has
  # a certificate, the one that issued it, and one the user already has.
  wrapper <- file.path(dir, "run.ps1")
  writeLines(c(
    "param($Script, $Log, $Status)",
    "function Certificate($Thumbprint, $HasPrivateKey) {",
    "  [pscustomobject]@{ Thumbprint = $Thumbprint; HasPrivateKey = $HasPrivateKey }",
    "}",
    "$global:Store = @((Certificate 'OWN' $true), (Certificate 'ROOT' $false))",
    "$global:File = @((Certificate 'ISSUER' $false), (Certificate 'ROOT' $false), (Certificate 'LEAF' $true))",
    "function Get-ChildItem($Path) { $global:Store }",
    "function Get-PfxData($FilePath, $Password) {",
    "  @{ EndEntityCertificates = @($global:File[2]); OtherCertificates = $global:File[0..1] }",
    "}",
    "function Import-PfxCertificate($FilePath, $CertStoreLocation, $Password) {",
    "  $global:Store += $global:File[0], $global:File[2]",
    "  # Another program adds one meanwhile.",
    "  $global:Store += Certificate 'OTHER' $true",
    "  $global:File[2]",
    "}",
    "function Remove-Item($Path, [switch]$DeleteKey) {",
    "  Add-Content $Log \"remove $($Path -replace '.*\\\\') $DeleteKey\"",
    "}",
    "function Signtool {",
    "  Add-Content $Log ($args -join '|')",
    "  Add-Content $Log \"modules $env:PSModulePath\"",
    "  Add-Content $Log \"home $([IO.Path]::Combine($PSHOME, 'Modules'))\"",
    "  $global:LASTEXITCODE = $Status",
    "}",
    "function Start-Sleep { }",
    "# As when PowerShell 7 started R.",
    "$env:PSModulePath = '/PowerShell 7/Modules' + [IO.Path]::PathSeparator + $env:PSModulePath",
    "# Join-Path is in one of the modules that cannot be loaded then.",
    "function Join-Path { throw 'no Join-Path yet' }",
    "& $Script 'C:/some app/app.exe'",
    "exit $LASTEXITCODE"
  ), wrapper)

  script <- system.file("tauri", "sign-windows.ps1", package = "shinytauri")
  run <- function(status) {
    log <- withr::local_tempfile()
    result <- processx::run(
      powershell,
      c("-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", wrapper,
        script, log, status),
      error_on_status = FALSE,
      env = c("current", SHINYTAURI_SIGN_CERTIFICATE = "cert.pfx",
              SHINYTAURI_SIGN_PASSWORD = "hunter2", SHINYTAURI_SIGN_DESCRIPTION = "Demo App",
              SHINYTAURI_SIGN_TIMESTAMP_URL = "http://time.example",
              TAURI_WINDOWS_SIGNTOOL_PATH = "Signtool", POWERSHELL_TELEMETRY_OPTOUT = "1",
              POWERSHELL_UPDATECHECK = "Off")
    )
    expect_no_match(paste(result$stdout, result$stderr), "hunter2", fixed = TRUE)
    list(status = result$status, stderr = result$stderr,
         log = if (file.exists(log)) readLines(log) else character(0))
  }

  signed <- run(0)
  expect_equal(signed$status, 0, info = signed$stderr)
  expect_equal(signed$log[[1]], paste0(
    "sign|/fd|sha256|/sha1|LEAF|/d|Demo App|/tr|http://time.example|/td|sha256|C:/some app/app.exe"
  ))
  # Only Windows PowerShell's own modules are left.
  expect_equal(sub("^modules ", "", signed$log[[2]]), sub("^home ", "", signed$log[[3]]))
  # What came from the file goes, with its key, and nothing else.
  removed <- c("remove ISSUER False", "remove LEAF True")
  expect_setequal(signed$log[-(1:3)], removed)

  failed <- run(1)
  expect_equal(failed$status, 1)
  expect_setequal(grep("^remove", failed$log, value = TRUE), removed)
})

test_that("a sign command without signtool stops before the build when Tauri needs it", {
  local_signing_env()
  rec <- local_fake_tauri_build("win", "x64")
  local_mocked_bindings(find_signtool = function() NULL)
  config <- list(signing = list(win = list(sign_command = "mysigner %1")))
  appdir <- local_stub_app()
  build <- function() {
    build_tauri_app(appdir, file.path(withr::local_tempdir(), "tauri-app"), app_name = "Demo App",
                    runtime_strategy = "system", sign = TRUE, config = config, verbose = FALSE)
  }
  expect_no_error(build())

  # Tauri asks signtool whether these are signed, whatever the command is.
  before <- length(rec$calls)
  writeLines("library", file.path(appdir, "helper.dll"))
  err <- expect_error(build(), class = "shinytauri_build_failed")
  expect_s3_class(err$parent, "shinytauri_signing_tool_missing")
  expect_false("build" %in% unlist(lapply(rec$calls[-seq_len(before)], function(call) call$args[[1]])))

  local_mocked_bindings(find_signtool = function() "C:/kits/signtool.exe")
  expect_no_error(build())
})

# --- Linux ---

# Puts a fake gpg first on PATH, which knows only the key "KEY1".
local_fake_gpg <- function(env = parent.frame()) {
  skip_on_os("windows")
  dir <- withr::local_tempdir(.local_envir = env)
  writeLines(c("#!/bin/sh", paste0("echo \"$@\" >> '", dir, "/log'"),
               "[ \"$3\" = KEY1 ]"), file.path(dir, "gpg"))
  Sys.chmod(file.path(dir, "gpg"), "0755")
  withr::local_path(dir, .local_envir = env)
  dir
}

test_that("gpg_sign passes the AppImage's key and fails the build when signing does", {
  local_host("linux", "x64")
  local_fake_gpg()
  config <- signed_config(linux = list(gpg_sign = TRUE))
  local_signing_env(GPG_KEY = "KEY1", APPIMAGETOOL_SIGN_PASSPHRASE = "hunter2")
  expect_equal(resolve_signing(config, "linux")$env,
               c(SIGN = "1", SIGN_KEY = "KEY1", APPIMAGETOOL_FORCE_SIGN = "1",
                 APPIMAGETOOL_SIGN_PASSPHRASE = "hunter2"))
  expect_length(resolve_signing(signed_config(), "linux")$env, 0)
})

test_that("an AppImage needs a key that gpg has, by its ID", {
  local_host("linux", "x64")
  log <- file.path(local_fake_gpg(), "log")
  config <- signed_config(linux = list(gpg_sign = TRUE))
  for (key in c(NA, "", "KEY2", "-----BEGIN PGP PRIVATE KEY BLOCK-----")) {
    local_signing_env(GPG_KEY = key)
    err <- expect_error(validate_signing_config(config, platform = "linux"),
                        class = "shinytauri_signing_gpg_key_missing")
    expect_no_match(conditionMessage(err), "PRIVATE KEY", fixed = TRUE)
  }
  # A key pasted into the variable never reaches gpg's command line.
  expect_equal(readLines(log), "--batch --list-secret-keys KEY2")

  local_signing_env(GPG_KEY = "KEY1")
  withr::local_envvar(PATH = withr::local_tempdir())
  expect_error(validate_signing_config(config, platform = "linux"),
               class = "shinytauri_signing_tool_missing")
})

test_that("an rpm needs its own key, and a deb stays unsigned", {
  local_host("mac")
  config <- signed_config(linux = list(gpg_sign = TRUE), build = list(formats = "rpm"))
  local_signing_env(GPG_KEY = "KEY1")
  expect_error(validate_signing_config(config, platform = "linux"),
               class = "shinytauri_signing_rpm_key_missing")

  local_signing_env(GPG_KEY = "KEY1", TAURI_SIGNING_RPM_KEY = "armoured",
                    TAURI_SIGNING_RPM_KEY_PASSPHRASE = "hunter2")
  env <- resolve_signing(config, "linux")$env
  expect_equal(env[["TAURI_SIGNING_RPM_KEY"]], "armoured")
  expect_equal(env[["TAURI_SIGNING_RPM_KEY_PASSPHRASE"]], "hunter2")

  config$build$formats <- "deb"
  expect_warning(validate_signing_config(config, platform = "linux"),
                 class = "shinytauri_signing_deb_unsigned")
})

# --- Builds ---

# Build a system app for a pretended platform; `...` goes to build_tauri_app().
build_signed <- function(out, config, ..., verbose = FALSE) {
  build_tauri_app(local_stub_app(), out, app_name = "Demo App", runtime_strategy = "system",
                  sign = TRUE, config = config, verbose = verbose, ...)
}

test_that("an unsigned build asks for an ad-hoc signature and hides the credentials", {
  local_signing_env(APPLE_CERTIFICATE = "left over", APPLE_ID = "me@example.com",
                    APPLE_SIGNING_IDENTITY = "Someone else", SIGN = "1")
  rec <- local_fake_tauri_build()
  out <- file.path(withr::local_tempdir(), "tauri-app")
  build_tauri_app(local_stub_app(), out, runtime_strategy = "system", verbose = FALSE)

  macos <- jsonlite::read_json(file.path(out, "src-tauri", "tauri.conf.json"))$bundle$macOS
  expect_equal(macos$signingIdentity, "-")
  # An app that was never signed must not lose what it could do, such as
  # controlling other apps.
  expect_false(macos$hardenedRuntime)
  expect_false(any(SIGNING_ENV_VARS %in% names(build_call(rec)$env)))
})

test_that("a signed Windows build copies the script and keeps the certificate outside the project", {
  # It puts the certificate in a private folder, and Windows has other modes.
  local_signing_env(WIN_CSC_LINK = fake_certificate(), WIN_CSC_KEY_PASSWORD = "hunter2-win")
  rec <- local_fake_tauri_build("win", "x64")
  local_mocked_bindings(find_signtool = function() "C:/kits/signtool.exe")
  out <- file.path(withr::local_tempdir(), "tauri-app")
  texts <- capture_messages(build_signed(out, NULL, verbose = TRUE))

  expect_true(file.exists(file.path(out, "src-tauri", "sign-windows.ps1")))
  call <- build_call(rec)
  expect_equal(call$env[["SHINYTAURI_SIGN_PASSWORD"]], "hunter2-win")
  expect_equal(call$env[["SHINYTAURI_SIGN_DESCRIPTION"]], "Demo App")
  expect_equal(call$env[["TAURI_CLI_VERBOSITY"]], "0")
  expect_false("WIN_CSC_LINK" %in% names(call$env))
  # The decoded certificate is gone once the build ends.
  expect_false(file.exists(call$env[["SHINYTAURI_SIGN_CERTIFICATE"]]))

  expect_no_secret(all_text(out, c(messages = paste(texts, collapse = ""),
                                   args = paste(call$args, collapse = " "))),
                   c("hunter2-win", fake_certificate()))
})

test_that("a signed Linux build passes its keys in the environment only", {
  local_fake_gpg()
  secrets <- c("hunter2-appimage", "armoured-rpm-key", "hunter2-rpm")
  local_signing_env(GPG_KEY = "KEY1", APPIMAGETOOL_SIGN_PASSPHRASE = secrets[[1]],
                    TAURI_SIGNING_RPM_KEY = secrets[[2]],
                    TAURI_SIGNING_RPM_KEY_PASSPHRASE = secrets[[3]])
  rec <- local_fake_tauri_build("linux", "x64")
  out <- file.path(withr::local_tempdir(), "tauri-app")
  texts <- capture_messages(build_signed(
    out, list(build = list(formats = "rpm"), signing = list(linux = list(gpg_sign = TRUE))),
    verbose = TRUE
  ))

  call <- build_call(rec)
  expect_equal(unname(call$env[c("APPIMAGETOOL_SIGN_PASSPHRASE", "TAURI_SIGNING_RPM_KEY",
                                 "TAURI_SIGNING_RPM_KEY_PASSPHRASE")]), secrets)
  expect_no_secret(all_text(out, c(messages = paste(texts, collapse = ""),
                                   args = paste(call$args, collapse = " "))), secrets)
})

test_that("a signing problem stops the build before anything is written", {
  local_signing_env()
  rec <- local_fake_tauri_build("win", "x64")
  local_mocked_bindings(find_signtool = function() "C:/kits/signtool.exe")
  out <- file.path(withr::local_tempdir(), "tauri-app")
  expect_error(build_signed(out, NULL), class = "shinytauri_signing_certificate_missing")
  expect_false(dir.exists(out))
  expect_length(rec$calls, 0)
})

# --- export() and app_check() ---

local_signing_app <- function(config = NULL, env = parent.frame()) {
  appdir <- local_stub_app(env = env)
  if (!is.null(config)) {
    yaml::write_yaml(config, fs::path(appdir, "_shinytauri.yml"))
  }
  appdir
}

# Run export() without shinylive or a dependency lookup, with the fake
# cargo-tauri.
local_recorded_build <- function(platform, arch, env = parent.frame()) {
  local_mocked_bindings(
    convert_app_to_shinylive = function(appdir, destdir, ...) {
      out <- fs::path(destdir, "shinylive-app")
      fs::dir_create(out)
      writeLines("<html></html>", fs::path(out, "index.html"))
      out
    },
    resolve_app_dependencies = function(...) NULL,
    .env = env
  )
  local_fake_tauri_build(platform, arch, env = env)
}

test_that("export() signs with the argument or with signing.sign, and warns once", {
  local_fake_gpg()
  local_signing_env(GPG_KEY = "KEY1")
  config <- list(build = list(formats = "deb"), signing = list(linux = list(gpg_sign = TRUE)))
  rec <- local_recorded_build("linux", "x64")
  run <- function(config, ...) {
    export(local_signing_app(config), fs::path(withr::local_tempdir(), "out"),
           verbose = FALSE, ...)
  }
  signed <- function() "SIGN_KEY" %in% names(rec$calls[[length(rec$calls)]]$env)

  expect_no_warning(run(config))
  expect_false(signed())

  warnings <- capture_warnings(run(config, sign = TRUE))
  expect_length(warnings, 1)
  expect_match(warnings, "deb stays unsigned", fixed = TRUE)
  expect_true(signed())

  config$signing$sign <- TRUE
  expect_warning(run(config), class = "shinytauri_signing_deb_unsigned")
  expect_true(signed())
})

test_that("app_check() reports the signing errors and warnings", {
  local_no_tauri_lookup()
  local_tauri_toolchain_ok()
  local_host("win", "x64")
  local_mocked_bindings(find_signtool = function() NULL)
  local_signing_env(APPLE_KEYCHAIN_PROFILE = "profile")
  appdir <- local_signing_app()
  check <- function(...) expect_no_warning(app_check(appdir, verbose = FALSE, ...))

  expect_false(any(grepl("sign|certificate|notar", check(platform = "win")$errors)))
  expect_match(check(platform = "win", sign = TRUE)$errors, "signtool.exe", fixed = TRUE, all = FALSE)
  expect_match(check(platform = "mac", sign = TRUE)$warnings, "APPLE_KEYCHAIN_PROFILE",
               fixed = TRUE, all = FALSE)
})
