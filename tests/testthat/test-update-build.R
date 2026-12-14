# What a build with updates adds to the project and to dist, and latest.json,
# the feed that the installed apps read.

read_project <- function(out) {
  list(
    conf = jsonlite::read_json(file.path(out, "src-tauri", "tauri.conf.json")),
    settings = jsonlite::read_json(file.path(out, "resources", "shinytauri.json"))
  )
}

# Build a stub app with the fake cargo-tauri; returns list(out, rec, texts).
build_with_updates <- function(config = update_settings(), platform = "mac", arch = "arm64",
                               targets = arch, app_name = "Demo App", env = parent.frame()) {
  rec <- local_fake_tauri_build(platform, arch, env = env)
  signer <- local_fake_signer(env = env)
  out <- file.path(withr::local_tempdir(.local_envir = env), "tauri-app")
  texts <- capture_messages(build_tauri_app(
    local_stub_app(env = env), out, app_name = app_name, runtime_strategy = "system",
    arch = targets, config = config, verbose = TRUE
  ))
  list(out = out, rec = rec, signer = signer, texts = paste(texts, collapse = ""),
       dist = list.files(file.path(out, "dist"), recursive = TRUE, include.dirs = FALSE))
}

# --- The addresses and the project's settings ---

test_that("the feed and the update files are found by the provider's addresses", {
  github <- update_settings(github = list(owner = "me", repo = "my.app"))
  expect_equal(update_addresses(github, "1.2.0"), list(
    feed = "https://github.com/me/my.app/releases/latest/download/latest.json",
    files = "https://github.com/me/my.app/releases/download/v1.2.0/"
  ))
  # A plus sign means a space to some servers.
  expect_equal(update_addresses(github, "1.2.0+4")$files,
               "https://github.com/me/my.app/releases/download/v1.2.0%2B4/")
  for (url in c("https://a.example/app", "https://a.example/app/", "https://a.example/app//")) {
    generic <- update_settings(provider = "generic", generic = list(url = url))
    expect_equal(update_addresses(generic, "1.2.0"), list(
      feed = "https://a.example/app/latest.json", files = "https://a.example/app/"
    ))
  }
})

test_that("a generic address is a folder", {
  for (url in c("https://a.example/app?token=1", "https://a.example/#app")) {
    expect_error(check_generic_update_url(url), class = "shinytauri_invalid_update_url")
  }
})

test_that("tauri.conf.json gets the updater's settings only with updates on", {
  conf <- function(config) {
    out <- withr::local_tempdir()
    jsonlite::read_json(write_tauri_conf(out, tauri_conf(
      "Demo", "demo", "1.2.0", "com.example.demo", config, c("app", "dmg")
    )))
  }
  off <- conf(list())
  expect_false("plugins" %in% names(off))
  expect_false("createUpdaterArtifacts" %in% names(off$bundle))
  expect_equal(conf(update_settings(enabled = FALSE)), off)

  on <- conf(update_settings())
  expect_true(on$bundle$createUpdaterArtifacts)
  expect_equal(on$plugins, list(updater = list(
    pubkey = fake_update_pubkey(),
    endpoints = list("https://github.com/me/demo/releases/latest/download/latest.json")
  )))
  on$plugins <- on$bundle$createUpdaterArtifacts <- NULL
  expect_equal(on, off)

  # The updater refuses an http address without this setting, localhost too.
  http <- conf(update_settings(provider = "generic", generic = list(url = "http://localhost:80")))
  expect_true(http$plugins$updater$dangerousInsecureTransportProtocol)
})

test_that("shinytauri.json gets the updates section only with updates on", {
  local_update_key()
  off <- read_project(build_with_updates(list())$out)$settings
  expect_false("updates" %in% names(off))

  on <- read_project(build_with_updates()$out)$settings
  expect_identical(on$updates, list(check_on_startup = TRUE, auto_download = FALSE,
                                    auto_install = FALSE))
  other <- update_settings(check_on_startup = FALSE, auto_download = TRUE, auto_install = TRUE)
  expect_identical(read_project(build_with_updates(other)$out)$settings$updates,
                   list(check_on_startup = FALSE, auto_download = TRUE, auto_install = TRUE))
})

# --- What a build leaves in dist ---

test_that("a macOS build leaves the archive, its signature and the feed", {
  local_update_key()
  built <- build_with_updates()
  archive <- "demo-app_0.0.1_darwin-aarch64.app.tar.gz"
  version <- read_project(built$out)$conf$version
  archive <- sub("0.0.1", version, archive, fixed = TRUE)
  expect_setequal(grep("Demo App.app/", built$dist, value = TRUE, invert = TRUE, fixed = TRUE),
                  c(archive, paste0(archive, ".sig"), "latest.json",
                    paste0("Demo App_", version, "_aarch64.dmg")))

  feed <- jsonlite::read_json(file.path(built$out, "dist", "latest.json"))
  expect_equal(feed$version, version)
  expect_match(feed$pub_date, "^\\d{4}-\\d{2}-\\d{2}T\\d{2}:\\d{2}:\\d{2}Z$")
  expect_named(feed$platforms, c("darwin-aarch64-app", "darwin-aarch64"))
  entry <- list(
    signature = fake_update_signature(file = "aarch64 Demo App.app.tar.gz"),
    url = paste0("https://github.com/me/demo/releases/download/v", version, "/", archive)
  )
  expect_equal(feed$platforms[["darwin-aarch64"]][names(entry)], entry)
  expect_equal(feed$platforms[["darwin-aarch64-app"]], feed$platforms[["darwin-aarch64"]])
  expect_match(built$texts, paste0("v", version), fixed = TRUE)
})

test_that("two Mac architectures share one feed and differ in their file names", {
  local_update_key()
  built <- build_with_updates(targets = c("arm64", "x64"))
  archives <- grep("\\.app\\.tar\\.gz$", built$dist, value = TRUE)
  expect_equal(sub("_[^_]*_", "_*_", basename(archives)),
               c("demo-app_*_darwin-aarch64.app.tar.gz", "demo-app_*_darwin-x86_64.app.tar.gz"))
  expect_equal(grep("latest.json", built$dist, value = TRUE), "latest.json")
  platforms <- jsonlite::read_json(file.path(built$out, "dist", "latest.json"))$platforms
  expect_setequal(names(platforms), c("darwin-aarch64-app", "darwin-aarch64",
                                      "darwin-x86_64-app", "darwin-x86_64"))
  expect_equal(platforms[["darwin-x86_64"]]$signature,
               fake_update_signature(file = "x86_64 Demo App.app.tar.gz"))
})

test_that("on Windows and Linux the installers are the update files", {
  local_update_key()
  cases <- list(
    list(platform = "win", formats = "msi", arch = "x64", os = "windows-x86_64",
         endings = c(nsis = "-setup.exe", msi = ".msi"), primary = "nsis"),
    list(platform = "win", formats = NULL, arch = "arm64", os = "windows-aarch64",
         endings = c(nsis = "-setup.exe"), primary = "nsis"),
    list(platform = "linux", formats = c("rpm", "deb"), arch = "x64", os = "linux-x86_64",
         endings = c(appimage = ".AppImage", deb = ".deb", rpm = ".rpm"), primary = "appimage")
  )
  for (case in cases) {
    config <- update_settings()
    config$app$version <- "1.2.0"
    config$build$formats <- case$formats
    built <- build_with_updates(config, case$platform, case$arch)
    files <- paste0("demo-app_1.2.0_", case$os, case$endings)
    expect_setequal(built$dist, c(files, paste0(files, ".sig"), "latest.json"))

    platforms <- jsonlite::read_json(file.path(built$out, "dist", "latest.json"))$platforms
    expect_setequal(names(platforms), c(case$os, paste0(case$os, "-", names(case$endings))))
    expect_equal(platforms[[case$os]], platforms[[paste0(case$os, "-", case$primary)]])
    for (i in seq_along(files)) {
      entry <- platforms[[paste0(case$os, "-", names(case$endings)[[i]])]]
      expect_equal(basename(entry$url), files[[i]])
      expect_equal(entry$signature,
                   readLines(file.path(built$out, "dist", paste0(files[[i]], ".sig")), warn = FALSE))
    }
  }
})

test_that("a missing signature stops the build", {
  local_update_key()
  local_fake_tauri_build()
  local_fake_signer()
  fake <- run_tauri_cli
  local_mocked_bindings(run_tauri_cli = function(cli, args, project_dir, env, ...) {
    fake(cli, args, project_dir, env = env)
    unlink(list.files(env[["CARGO_TARGET_DIR"]], "\\.sig$", recursive = TRUE, full.names = TRUE))
  })
  err <- expect_error(
    build_tauri_app(local_stub_app(), file.path(withr::local_tempdir(), "out"),
                    runtime_strategy = "system", config = update_settings(), verbose = FALSE),
    class = "shinytauri_build_failed"
  )
  expect_s3_class(err$parent, "shinytauri_update_file_missing")
})

test_that("a build without updates is the same as ever, also with a key set", {
  tree <- function(out) {
    files <- list.files(out, recursive = TRUE, all.files = TRUE)
    stats::setNames(tools::md5sum(file.path(out, files)), files)
  }
  local_signing_env()
  plain <- build_with_updates(list())
  local_update_key()
  with_key <- build_with_updates(list(updates = list(enabled = FALSE, pubkey = "no/such.pub")))
  expect_equal(tree(with_key$out), tree(plain$out))
  expect_true(any(grepl("_aarch64\\.dmg$", plain$dist)))
  expect_false(any(grepl("latest\\.json|\\.sig$|\\.tar\\.gz$", plain$dist)))
  expect_length(with_key$signer$calls, 0)
  expect_false(any(grepl("PRIVATE_KEY", names(with_key$rec$calls[[1]]$env))))
})

# --- The key during a build ---

test_that("the key and its password reach the CLI in its environment only", {
  path <- withr::local_tempfile()
  writeLines(fake_update_key(), path)
  secrets <- c("hunter2-updates", fake_update_key())
  local_update_key(path, password = secrets[[1]])
  built <- build_with_updates()

  call <- Filter(function(call) call$args[[1]] == "build", built$rec$calls)[[1]]
  expect_equal(call$env[["TAURI_SIGNING_PRIVATE_KEY"]], fake_update_key())
  expect_equal(call$env[["TAURI_SIGNING_PRIVATE_KEY_PASSWORD"]], secrets[[1]])
  expect_equal(call$env[["TAURI_CLI_VERBOSITY"]], "0")
  args <- unlist(lapply(c(built$rec$calls, built$signer$calls), `[[`, "args"))
  expect_no_secret(all_text(built$out, c(messages = gsub("\\s", "", built$texts),
                                         args = paste(args, collapse = " "))), secrets)
})

test_that("a failed build does not show the key", {
  secrets <- c("hunter2-updates", fake_update_key())
  path <- withr::local_tempfile()
  writeLines(fake_update_key(), path)
  local_update_key(path, password = secrets[[1]])
  dir <- withr::local_tempdir()
  dir.create(file.path(dir, "src-tauri"))
  local_mocked_bindings(run = function(...) {
    list(status = 1L, stdout = "", stderr = paste("failed with", secrets, collapse = "\n"))
  }, .package = "processx")
  err <- expect_error(
    run_tauri_cli("cargo-tauri", "build", dir, verbose = FALSE,
                  env = tauri_cli_env(values = resolve_updates(update_settings())$env)),
    class = "shinytauri_tauri_cli_failed"
  )
  expect_match(conditionMessage(err), "failed with ****", fixed = TRUE)
  expect_no_secret(c(message = conditionMessage(err)), secrets)
})

test_that("a key problem stops a build and a suite before anything is written", {
  local_fake_tauri_build()
  local_fake_signer(number = 2)
  out <- file.path(withr::local_tempdir(), "tauri-app")
  build <- function() {
    build_tauri_app(local_stub_app(), out, runtime_strategy = "system",
                    config = update_settings(), verbose = FALSE)
  }
  local_signing_env()
  local_mocked_bindings(validate_rust_toolchain = function(...) stop("too late"))
  expect_error(build(), class = "shinytauri_update_key_missing")

  local_tauri_toolchain_ok()
  local_update_key()
  expect_error(build(), class = "shinytauri_update_key_mismatch")
  expect_false(dir.exists(out))
})

# --- export() and app_check() ---

local_update_app <- function(config = update_settings(), env = parent.frame()) {
  appdir <- local_stub_app(env = env)
  yaml::write_yaml(config, file.path(appdir, "_shinytauri.yml"))
  appdir
}

test_that("export() reads updates.pubkey from the app folder", {
  local_update_key()
  local_fake_tauri_build()
  local_fake_signer()
  local_mocked_bindings(resolve_app_dependencies = function(...) NULL)
  app <- local_update_app(update_settings(pubkey = "keys/app.key.pub"))
  dir.create(file.path(app, "keys"))
  writeLines(fake_update_pubkey(), file.path(app, "keys", "app.key.pub"))
  out <- file.path(withr::local_tempdir(), "out")
  export(app, out, runtime_strategy = "system", verbose = FALSE)
  conf <- read_project(file.path(out, "tauri-app"))$conf
  expect_equal(conf$plugins$updater$pubkey, fake_update_pubkey())
})

test_that("export() stops for a missing key before it converts the app", {
  local_signing_env()
  local_fake_tauri_build()
  local_mocked_bindings(
    resolve_app_dependencies = function(...) NULL,
    convert_app_to_shinylive = function(...) stop("too late")
  )
  config <- update_settings()
  app <- local_update_app(config)
  out <- file.path(withr::local_tempdir(), "out")
  expect_error(export(app, out, verbose = FALSE), class = "shinytauri_update_key_missing")
  expect_false(dir.exists(out))
  # Without a build there is nothing to sign.
  expect_no_error(export(app, out, runtime_strategy = "system", build = FALSE, verbose = FALSE))
})

test_that("app_check() reports what updates are missing", {
  local_signing_env()
  local_no_tauri_lookup()
  local_tauri_toolchain_ok()
  local_host("mac")
  check <- function(config) app_check(local_update_app(config), verbose = FALSE)
  config <- update_settings()
  expect_match(check(config)$errors, "TAURI_SIGNING_PRIVATE_KEY", fixed = TRUE, all = FALSE)
  config$updates$pubkey <- "no/such.pub"
  expect_match(check(config)$errors, "neither a public key", fixed = TRUE, all = FALSE)
  config$updates$pubkey <- NULL
  expect_match(check(config)$errors, "generate_update_keys", fixed = TRUE, all = FALSE)
  config$updates$enabled <- FALSE
  expect_false(any(grepl("update", check(config)$errors)))
  local_update_key()
  expect_false(any(grepl("update", check(update_settings())$errors)))
})

test_that("a private key in the app folder stops before anything is written", {
  local_fake_tauri_build()
  local_fake_signer()
  local_mocked_bindings(resolve_app_dependencies = function(...) NULL)
  out <- file.path(withr::local_tempdir(), "out")
  app <- local_update_app(update_settings(pubkey = "app.key.pub"))
  writeLines(fake_update_pubkey(), file.path(app, "app.key.pub"))
  writeLines(fake_update_key(), file.path(app, "app.key"))

  # The folder counts, not how the variable spells the path, or holds the text.
  for (key in c(file.path(app, "app.key"), file.path(app, "..", basename(app), "app.key"),
                fake_update_key())) {
    local_update_key(key)
    err <- expect_error(export(app, out, runtime_strategy = "system", verbose = FALSE),
                        class = "shinytauri_update_key_in_app")
    expect_match(conditionMessage(err), "app.key", fixed = TRUE)
    expect_match(conditionMessage(err), "~/.tauri", fixed = TRUE)
    expect_no_secret(c(message = conditionMessage(err)), fake_update_key())
  }
  # The files go into the app later, so a build is not needed for this.
  expect_error(export(app, out, runtime_strategy = "system", build = FALSE, verbose = FALSE),
               class = "shinytauri_update_key_in_app")
  expect_error(build_tauri_app(app, out, runtime_strategy = "system", verbose = FALSE),
               class = "shinytauri_update_key_in_app")
  expect_false(dir.exists(out))

  unlink(file.path(app, "app.key"))
  expect_no_error(export(app, out, runtime_strategy = "system", verbose = FALSE))
})

test_that("a private key in an app of a suite stops the suite", {
  local_update_key()
  local_fake_tauri_build()
  suite <- withr::local_tempdir()
  for (id in c("one", "two")) {
    dir.create(file.path(suite, id))
    writeLines("library(shiny)\nshinyApp(fluidPage(), function(input, output) {})",
               file.path(suite, id, "app.R"))
  }
  apps <- lapply(c("one", "two"), function(id) list(id = id, name = id, path = id))
  config <- c(update_settings(), list(apps = apps, build = list(runtime_strategy = "system")))
  yaml::write_yaml(config, file.path(suite, "_shinytauri.yml"))
  out <- file.path(withr::local_tempdir(), "out")
  local_mocked_bindings(resolve_suite_dependencies = function(...) stop("looked for keys"))

  # Only the folders of the apps are copied.
  writeLines(fake_update_key(), file.path(suite, "app.key"))
  expect_error(export(suite, out, verbose = FALSE), "looked for keys")
  file.rename(file.path(suite, "app.key"), file.path(suite, "two", "app.key"))
  expect_error(export(suite, out, verbose = FALSE), class = "shinytauri_update_key_in_app")

  local_no_tauri_lookup()
  expect_match(app_check(suite, verbose = FALSE)$errors, "two/app.key", fixed = TRUE, all = FALSE)
})

test_that("app_check() reports a private key in the app folder", {
  local_update_key()
  local_no_tauri_lookup()
  local_tauri_toolchain_ok()
  local_host("mac")
  app <- local_update_app()
  writeLines(fake_update_key(), file.path(app, "app.key"))
  result <- app_check(app, verbose = FALSE)
  expect_false(result$pass)
  expect_match(result$errors, "app.key", fixed = TRUE, all = FALSE)
  expect_no_secret(c(errors = paste(result$errors, collapse = "")), fake_update_key())
})

# --- merge_latest_json() ---

# Write a feed with an entry for each of `targets`.
local_feed <- function(targets, version = "1.2.0", ..., env = parent.frame()) {
  path <- withr::local_tempfile(fileext = ".json", .local_envir = env)
  platforms <- lapply(stats::setNames(nm = targets), function(target) {
    list(signature = paste("sig", target), url = paste0("https://a.example/", target))
  })
  jsonlite::write_json(list(version = version, ..., platforms = platforms), path, auto_unbox = TRUE)
  path
}

test_that("merge_latest_json joins the feeds of each system", {
  mac <- local_feed(c("darwin-aarch64", "darwin-aarch64-app"), pub_date = "2026-01-02T03:04:05Z")
  win <- local_feed(c("windows-x86_64", "windows-x86_64-nsis"), pub_date = "2026-01-02T03:09:05Z",
                    notes = "Faster")
  out <- file.path(withr::local_tempdir(), "latest.json")
  expect_identical(merge_latest_json(c(mac, win), out), out)
  feed <- jsonlite::read_json(out)
  expect_equal(feed$version, "1.2.0")
  expect_equal(feed$pub_date, "2026-01-02T03:09:05Z")
  expect_equal(feed$notes, "Faster")
  expect_named(feed$platforms, c("darwin-aarch64", "darwin-aarch64-app",
                                 "windows-x86_64", "windows-x86_64-nsis"))
  expect_equal(feed$platforms[["windows-x86_64"]],
               list(signature = "sig windows-x86_64", url = "https://a.example/windows-x86_64"))
  # A single feed stays as it is, and the result can replace a file it read.
  merge_latest_json(out, out)
  expect_equal(jsonlite::read_json(out), feed)
})

test_that("merge_latest_json needs the file to write, and writes nothing without it", {
  withr::local_dir(withr::local_tempdir())
  expect_error(merge_latest_json(local_feed("darwin-aarch64")), "path")
  expect_equal(list.files(), character(0))
})

test_that("merge_latest_json stops for feeds that do not belong together", {
  out <- file.path(withr::local_tempdir(), "latest.json")
  a <- local_feed("darwin-aarch64")
  expect_error(merge_latest_json(c(a, local_feed("windows-x86_64", version = "1.3.0")), out),
               class = "shinytauri_update_feed_conflict")
  other <- local_feed("darwin-aarch64")
  expect_no_error(merge_latest_json(c(a, other), out))
  writeLines(gsub("a.example", "b.example", readLines(other)), other)
  unlink(out)
  expect_error(merge_latest_json(c(a, other), out), class = "shinytauri_update_feed_conflict")
  expect_false(file.exists(out))
})

test_that("merge_latest_json stops for a file that is not a feed", {
  out <- file.path(withr::local_tempdir(), "latest.json")
  text <- function(...) {
    path <- withr::local_tempfile(.local_envir = parent.frame())
    writeLines(c(...), path)
    path
  }
  for (bad in list(character(0), NULL, NA, "no/such/latest.json", text("not json"), text("[1, 2]"),
                   text('{"version": "1.0.0"}'), text('{"platforms": {"a": {"url": "x"}}}'),
                   text('{"version": "1.0.0", "platforms": {"a": {"url": "x"}}}'))) {
    expect_error(merge_latest_json(bad, out), class = "shinytauri_update_feed_unreadable")
  }
})

test_that("merge_latest_json stops when it cannot write the result", {
  feed <- local_feed("darwin-aarch64")
  dir <- withr::local_tempdir()
  for (path in list(file.path(dir, "release", "latest.json"), dir, "", NA_character_, 1, NULL)) {
    expect_no_warning(expect_error(merge_latest_json(feed, path),
                                   class = "shinytauri_update_feed_not_written"))
  }
  expect_equal(list.files(dir), character(0))
})

# --- The GitHub Actions template ---

read_template <- function() {
  yaml::read_yaml(system.file("templates", "github-actions-build.yml", package = "shinytauri"))
}

# The one step of a job that runs or uses `pattern`.
template_step <- function(template, job, pattern) {
  found <- Filter(function(s) any(grepl(pattern, c(s$run, s$uses))), template$jobs[[job]]$steps)
  expect_length(found, 1)
  found[[1]]
}

# The R code of a step, where the package is loaded and not installed.
step_code <- function(step) parse(text = gsub("shinytauri::", "", step$run, fixed = TRUE))

test_that("the workflow template builds with the keys and publishes one feed", {
  template <- read_template()
  text <- readLines(system.file("templates", "github-actions-build.yml", package = "shinytauri"))
  uses <- grep("secrets\\.", text, value = TRUE)
  secrets <- sub(".*secrets\\.([A-Z_]+).*", "\\1", uses)
  # Each step gets only its own secrets, each by its own name.
  build <- template_step(template, "build", "shinytauri::export")
  release <- template_step(template, "release", "gh-release")
  expect_setequal(c(names(build$env), "RELEASE_TOKEN"), secrets)
  expect_length(uses, length(unique(secrets)))
  expect_match(release$with$token, "secrets.RELEASE_TOKEN", fixed = TRUE)
  expect_contains(secrets, c("TAURI_SIGNING_PRIVATE_KEY", "TAURI_SIGNING_PRIVATE_KEY_PASSWORD"))
  expect_true(all(names(build$env) %in% SIGNING_ENV_VARS))

  expect_contains(strsplit(release$with$files, "\n")[[1]], "latest.json")
  expect_false(any(grepl("electron|node|npm", text, ignore.case = TRUE)))
  # AppImage has a variable of this name.
  expect_false(any(grepl("APPDIR", text, fixed = TRUE)))
})

test_that("each row of the workflow template builds its own target, whatever the config lists", {
  template <- read_template()
  step <- template_step(template, "build", "shinytauri::export")
  rows <- template$jobs$build$strategy$matrix$include
  local_update_key()
  local_mocked_bindings(resolve_app_dependencies = function(...) NULL)
  config <- c(update_settings(), list(build = list(
    runtime_strategy = "system", platforms = c("mac", "win", "linux"),
    architectures = c("x64", "arm64")
  )))
  app <- local_update_app(config)
  withr::local_envvar(stats::setNames(app, names(template$env)[[1]]))

  targets <- vapply(rows, function(row) {
    local_fake_tauri_build(row$platform, row$arch)
    local_fake_signer()
    withr::local_dir(withr::local_tempdir())
    run <- step$run
    for (name in names(row)) {
      run <- gsub(paste0("${{ matrix.", name, " }}"), row[[name]], run, fixed = TRUE)
    }
    suppressMessages(eval(step_code(list(run = run))))
    names(jsonlite::read_json("build/tauri-app/dist/latest.json")$platforms)[[2]]
  }, "")
  expect_equal(targets, c("darwin-aarch64", "darwin-x86_64", "windows-x86_64", "linux-x86_64"))
  # The runner of a row is of its platform and architecture.
  runners <- vapply(rows, `[[`, "", "os")
  expect_equal(runners, c("macos-latest", "macos-15-intel", "windows-latest", "ubuntu-22.04"))
})

test_that("the workflow template installs the Rust that the config names", {
  template <- read_template()
  step <- template_step(template, "build", "install_rust")
  app <- local_stub_app()
  withr::local_envvar(stats::setNames(app, names(template$env)[[1]]))
  local_mocked_bindings(install_rust = function(version = NULL, ...) list(version = version))
  run <- function() suppressMessages(withr::with_output_sink(nullfile(), eval(step_code(step))))
  expect_null(run()$version)
  writeLines(c("rust:", "  version: \"1.95.0\""), file.path(app, "_shinytauri.yml"))
  expect_equal(run()$version, "1.95.0")
  # The secrets are for the build alone.
  expect_null(step$env)
})

# Run the merge step in a folder with a feed of two systems.
run_merge_step <- function(urls, repository = "me/app", tag = "v1.2.0") {
  withr::local_dir(withr::local_tempdir())
  for (target in names(urls)) {
    dir.create(file.path("artifacts", target), recursive = TRUE)
    entry <- list(signature = "s", url = urls[[target]])
    jsonlite::write_json(list(version = "1.2.0", platforms = stats::setNames(list(entry), target)),
                         file.path("artifacts", target, "latest.json"), auto_unbox = TRUE)
  }
  withr::local_envvar(GITHUB_REF_NAME = tag, RELEASE_REPOSITORY = repository)
  eval(step_code(template_step(read_template(), "release", "merge_latest_json")))
  list(feed = jsonlite::read_json("latest.json"), left = list.files("artifacts", recursive = TRUE))
}

test_that("the workflow template's merge step joins the feeds of a release", {
  urls <- c("darwin-aarch64" = "https://github.com/me/app/releases/download/v1.2.0/a",
            "windows-x86_64" = "https://github.com/me/app/releases/download/v1.2.0/b")
  result <- run_merge_step(urls)
  expect_named(result$feed$platforms, names(urls))
  expect_length(result$left, 0)
  expect_error(run_merge_step(urls, tag = "v1.3.0"), "the tag must be v1.2.0", fixed = TRUE)
})

test_that("the workflow template stops when the apps look in another repository", {
  template <- read_template()
  release <- template_step(template, "release", "gh-release")
  expect_equal(template$env$RELEASE_REPOSITORY, "${{ github.repository }}")
  expect_equal(release$with$repository, "${{ env.RELEASE_REPOSITORY }}")

  urls <- c("darwin-aarch64" = "https://github.com/me/app-releases/releases/download/v1.2.0/a")
  for (repository in c("me/app", "me/app-releases-2", "you/app-releases")) {
    err <- expect_error(run_merge_step(urls, repository), "me/app-releases", fixed = TRUE)
    for (setting in c(repository, "RELEASE_REPOSITORY", "RELEASE_TOKEN", "updates.github")) {
      expect_match(conditionMessage(err), setting, fixed = TRUE)
    }
  }
  # GitHub does not tell upper and lower case apart.
  expect_no_error(run_merge_step(urls, "Me/App-Releases"))
  # The files of a web server are not in a release.
  expect_no_error(run_merge_step(c("darwin-aarch64" = "https://a.example/a")))
})
