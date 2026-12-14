expect_not_implemented <- function(object, what) {
  cnd <- expect_error(object, class = "shinytauri_not_implemented")
  expect_equal(cnd$what, what)
  expect_match(conditionMessage(cnd), "is not implemented yet", fixed = TRUE)
  invisible(cnd)
}

local_stub_app <- function(env = parent.frame()) {
  appdir <- withr::local_tempdir(.local_envir = env)
  writeLines("library(shiny)\nshinyApp(fluidPage(), function(input, output) {})",
             file.path(appdir, "app.R"))
  appdir
}

# Build Tauri apps without cargo: pretend to run on `platform`/`arch` with a
# working toolchain, and replace cargo-tauri with a recorder that writes what
# Tauri would. `icon` writes the five icon files into its -o folder. `build`
# writes into the target folder from CARGO_TARGET_DIR: first the copy of the
# project's resources that tauri-build makes, recording in
# `resource_copy_found` whether an older copy was still there; then with
# --no-bundle the release binary, otherwise (when `bundles` is TRUE) each
# requested bundle, named after the --target triple's architecture as Tauri
# names it, beside tauri-bundler's work files. When the project asks for update
# files, it writes the app's archive on macOS, and the signature of each update
# file. A bundled build's cached runtime is an empty folder, so no test
# downloads one. Returns the environment whose `calls` holds
# list(args, project_dir, env) for each run, invisibly.
local_fake_tauri_build <- function(platform = "mac", arch = "arm64", bundles = TRUE,
                                   env = parent.frame()) {
  local_host(platform, arch, env = env)
  local_cache_root(env = env)
  local_tauri_toolchain_ok(env = env)
  local_no_tauri_lookup(env = env)
  rt <- withr::local_tempdir(.local_envir = env)

  rec <- new.env()
  rec$calls <- list()
  rec$resource_copy_found <- logical(0)
  write_file <- function(path) {
    dir.create(dirname(path), recursive = TRUE, showWarnings = FALSE)
    writeLines("fake", path)
  }
  fake_icons <- function(args) {
    out <- args[[which(args == "-o") + 1L]]
    icons <- c("32x32.png", "128x128.png", "128x128@2x.png", "icon.icns", "icon.ico")
    for (icon in icons) write_file(file.path(out, icon))
  }
  fake_build <- function(args, project_dir, run_env) {
    conf <- jsonlite::read_json(file.path(project_dir, "src-tauri", "tauri.conf.json"))
    triple <- args[[which(args == "--target") + 1L]]
    release <- file.path(run_env[["CARGO_TARGET_DIR"]], triple, "release")
    copy <- file.path(release, "resources")
    rec$resource_copy_found <- c(rec$resource_copy_found, dir.exists(copy))
    write_file(file.path(copy, "shinytauri.json"))
    if ("--no-bundle" %in% args) {
      write_file(file.path(release, paste0(conf$mainBinaryName,
                                           if (platform == "win") ".exe")))
      return()
    }
    if (!bundles) return()
    cpu <- sub("-.*$", "", triple)
    arm <- cpu == "aarch64"
    name <- paste(conf$productName, conf$version, sep = "_")
    bundle <- file.path(release, "bundle")
    kinds <- strsplit(args[[which(args == "--bundles") + 1L]], ",", fixed = TRUE)[[1]]
    for (kind in kinds) {
      files <- switch(kind,
        app = file.path("macos", paste0(conf$productName, ".app"), "Contents", "Info.plist"),
        dmg = c(file.path("dmg", paste0(name, "_", if (arm) "aarch64" else "x64", ".dmg")),
                file.path("dmg", "bundle_dmg.sh")),
        nsis = file.path("nsis", paste0(name, "_", if (arm) "arm64" else "x64", "-setup.exe")),
        msi = file.path("msi", paste0(name, "_", if (arm) "arm64" else "x64", "_en-US.msi")),
        appimage = c(file.path("appimage", paste0(name, "_", if (arm) "aarch64" else "amd64", ".AppImage")),
                     file.path("appimage", paste0(conf$productName, ".AppDir"), "AppRun")),
        deb = {
          deb <- paste0(name, "_", if (arm) "arm64" else "amd64")
          c(file.path("deb", paste0(deb, ".deb")), file.path("deb", deb, "debian-binary"))
        },
        rpm = file.path("rpm", paste0(conf$productName, "-", conf$version, "-1.", cpu, ".rpm"))
      )
      for (file in files) write_file(file.path(bundle, file))
      if (isTRUE(conf$bundle$createUpdaterArtifacts) && kind != "dmg") {
        update <- if (kind == "app") paste0(dirname(dirname(files)), ".tar.gz") else files[[1]]
        write_file(file.path(bundle, update))
        writeLines(fake_update_signature(file = paste(cpu, basename(update))),
                   file.path(bundle, paste0(update, ".sig")), sep = "")
      }
    }
  }

  testthat::local_mocked_bindings(
    ensure_tauri_cli = function(verbose = TRUE) "/fake/cargo-tauri",
    rust_toolchain = function(version = NULL) list(source = "path", bin_dir = "/fake/bin"),
    run_tauri_cli = function(cli, args, project_dir, env = "current", verbose = TRUE) {
      rec$calls[[length(rec$calls) + 1L]] <- list(args = args, project_dir = project_dir, env = env)
      if (args[[1]] == "icon") fake_icons(args)
      if (args[[1]] == "build") fake_build(args, project_dir, env)
      invisible(list(status = 0L, stdout = "", stderr = ""))
    },
    cached_runtime_dir = function(...) rt,
    .env = env
  )
  invisible(rec)
}

# Pass build_multi_app()'s front steps, for suite tests about something else:
# a working toolchain and Tauri CLI, and no lookup of the newest Tauri or
# portable R. The host stays the real one, so a test that fixes its target
# to "mac" also calls local_host("mac").
local_suite_build_ok <- function(env = parent.frame()) {
  local_tauri_toolchain_ok(env = env)
  local_no_tauri_lookup(env = env)
  local_no_r_lookup(env = env)
  testthat::local_mocked_bindings(
    ensure_tauri_cli = function(verbose = TRUE) "/fake/cargo-tauri",
    .env = env
  )
}

# Skip the link check of the cached runtime that a bundled suite build makes
# before its embed, for tests that replace the embed: no runtime is
# downloaded.
local_no_cached_runtime <- function(env = parent.frame()) {
  testthat::local_mocked_bindings(
    cached_runtime_dir = function(...) "/fake/runtime",
    check_runtime_links = function(...) invisible(TRUE),
    .env = env
  )
}

# Make fs::dir_delete() fail for the resource copy in the target folder, as
# a virus scanner holding one of its files does on Windows, and delete
# everything else as usual. Returns an environment whose `keep_left(code)`
# runs `code`, muffling each shinytauri_resource_copy_left warning and
# keeping it in `left`.
local_stuck_resource_copy <- function(env = parent.frame()) {
  real_delete <- fs::dir_delete
  rec <- new.env()
  rec$left <- list()
  rec$keep_left <- function(code) {
    withCallingHandlers(code, shinytauri_resource_copy_left = function(w) {
      rec$left <- c(rec$left, list(w))
      invokeRestart("muffleWarning")
    })
  }
  testthat::local_mocked_bindings(
    dir_delete = function(path) {
      if (all(basename(path) == "resources" & basename(dirname(path)) == "release")) {
        stop("The process cannot access the file because it is being used by another process.")
      }
      real_delete(path)
    },
    .package = "fs",
    .env = env
  )
  rec
}

# Skip unless cargo is on PATH or in the toolchain rust_toolchain() finds.
skip_if_no_cargo <- function() {
  found <- nzchar(Sys.which("cargo")) || !is.null(rust_executable("cargo", rust_toolchain()))
  testthat::skip_if_not(found, "cargo is not installed")
}
