# The generated project's tauri.conf.json, Cargo.toml and icon set, and the
# one seam through which the build runs cargo-tauri.

# The Content Security Policy of every page the window shows. Tauri adds the
# hashes of the shell pages' inline scripts to script-src. It must leave
# style-src alone (dangerousDisableAssetCspModification), since a hash there
# would turn off 'unsafe-inline' and so the pages' inline styles.
TAURI_CSP <- paste(
  "default-src 'self'; connect-src ipc: http://ipc.localhost; img-src 'self' data:;",
  "style-src 'self' 'unsafe-inline'; script-src 'self'; frame-src 'none'; object-src 'none'"
)

#' Bundles built by default for a platform
#'
#' The app and a disk image on macOS, an NSIS installer on Windows and an
#' AppImage on Linux.
#'
#' @param platform Character. `"mac"`, `"win"` or `"linux"`.
#' @return Character vector of Tauri bundle names.
#' @keywords internal
default_bundles <- function(platform) {
  switch(platform,
    mac = c("app", "dmg"),
    win = "nsis",
    linux = "appimage"
  )
}

#' Every bundle a build makes
#'
#' The bundles of [default_bundles()] and the formats in `build.formats` that
#' `platform` builds (see [EXTRA_FORMATS]). Formats of another system are
#' left out: the Tauri CLI refuses them, and one `_shinytauri.yml` can serve
#' a build on each system. All that depends on the bundles asks here, so
#' `tauri.conf.json`, the CLI's `--bundles`, the copies in `dist/` and the
#' checks agree.
#'
#' @param platform Character vector of target platforms.
#' @param config List. The effective configuration, or `NULL`.
#' @return Character vector of Tauri bundle names, the default ones first.
#' @keywords internal
build_bundles <- function(platform, config = NULL) {
  c(unlist(lapply(platform, default_bundles)),
    intersect(config$build$formats, names(EXTRA_FORMATS)[EXTRA_FORMATS %in% platform]))
}

#' The app's Tauri configuration
#'
#' Builds the contents of `src-tauri/tauri.conf.json`. Every key exists in
#' the configuration schema of Tauri 2.13.0, the lowest version shinytauri
#' builds with. The window is not declared here: the wrapper opens it itself,
#' and never sets `withGlobalTauri`.
#'
#' The bundle takes its text from [app_metadata()]: the description (or
#' `"<slug> - Shiny Tauri App"`), the copyright, the author's name as the
#' publisher and an http or https homepage. `installer.license_file` becomes
#' `licenseFile`, the copy that [copy_installer_license()] writes, found
#' from `src-tauri/`, when `bundles` holds a Windows installer: on macOS Tauri
#' would make the disk image ask for an agreement. `installer.webview2` picks
#' how the Windows installer gets WebView2 (see [WEBVIEW2_INSTALL_MODES]);
#' every mode but `skip` installs it silently.
#'
#' `installer.per_machine` sets the NSIS installer's `installMode`, which is
#' Tauri's default, `currentUser`, when it is unset. An msi gets an
#' `upgradeCode` made from `identifier`. Tauri would make it from the product
#' name, so that an app with a new name would install beside the old one.
#'
#' A macOS app without a signature does not start on a Mac with Apple silicon,
#' so an unsigned build gets the ad-hoc identity `-`. Only a signed build gets
#' the hardened runtime, which Apple's notary service wants. It keeps an app
#' from what `entitlements.plist` does not allow: that has the camera and the
#' microphone, but not, for example, the control of other apps. Tauri adds the
#' `Info.plist` beside it, which has the texts that macOS shows when it asks
#' the user about the camera and the microphone.
#'
#' With updates on, Tauri also makes and signs the update files
#' (`createUpdaterArtifacts`), and the app reads the updater's settings from
#' `plugins.updater` ([updater_conf()]).
#'
#' With `menu.show_dev_tools` set to true, `build.features` selects the
#' wrapper crate's `devtools` feature, so the app is built with DevTools, and
#' with `tray.enabled` set to true its `tray` feature.
#'
#' @param product_name Character. The product name from
#'   [tauri_product_name()].
#' @param app_slug Character. The app slug, which names the binary.
#' @param version Character. The version from [tauri_app_version()].
#' @param identifier Character. The identifier from [tauri_identifier()].
#' @param config List. The effective configuration.
#' @param bundles Character vector. The bundles to build, from
#'   [build_bundles()].
#' @param signing List. The `conf` of [open_signing()], with what a signed
#'   build adds under `macOS` and `windows`, or `NULL`.
#' @return A list for [write_tauri_conf()]. Values that are JSON arrays are
#'   wrapped in [I()], so an array of one item stays an array.
#' @keywords internal
tauri_conf <- function(product_name, app_slug, version, identifier, config,
                       bundles, signing = NULL) {
  metadata <- app_metadata(config)
  license_file <- installer_license_path(config$installer$license_file, bundles)
  per_machine <- config$installer$per_machine
  webview2 <- config$installer$webview2 %||% SHINYTAURI_DEFAULTS$installer$webview2
  install_mode <- list(type = WEBVIEW2_INSTALL_MODES[[webview2]])
  # Tauri's skip mode has no silent field.
  if (install_mode$type != "skip") {
    install_mode$silent <- TRUE
  }
  windows <- list(webviewInstallMode = install_mode)
  if ("nsis" %in% bundles) {
    # Without these the installer and its uninstaller show NSIS's own icon.
    windows$nsis <- list(installerIcon = "icons/icon.ico", uninstallerIcon = "icons/icon.ico")
    if (!is.null(per_machine)) {
      windows$nsis$installMode <- if (isTRUE(per_machine)) "perMachine" else "currentUser"
    }
  }
  if ("msi" %in% bundles) {
    windows$wix <- list(upgradeCode = uuid_v5(identifier))
  }

  updater <- updater_conf(config, version)

  bundle <- list(
    active = TRUE,
    targets = I(bundles),
    createUpdaterArtifacts = if (!is.null(updater)) TRUE,
    icon = I(paste0("icons/", c("32x32.png", "128x128.png", "128x128@2x.png",
                                "icon.icns", "icon.ico"))),
    resources = list("../resources/" = "resources/"),
    shortDescription = metadata$description %||%
      paste(app_slug, "- Shiny Tauri App"),
    copyright = metadata$copyright,
    publisher = metadata$author$name,
    homepage = metadata$homepage,
    licenseFile = if (!is.null(license_file)) paste0("../", license_file),
    macOS = list(
      minimumSystemVersion = "15.0",
      signingIdentity = signing$macOS$signingIdentity %||% "-",
      hardenedRuntime = !is.null(signing$macOS$signingIdentity),
      entitlements = "entitlements.plist"
    ),
    windows = c(windows, signing$windows),
    linux = list(appimage = list(bundleMediaFramework = FALSE))
  )

  build <- list(frontendDist = "../ui")
  # The Tauri CLI passes these features to cargo. run_tauri_app() asks for
  # DevTools on the command line instead, never in this file.
  features <- c(
    if (isTRUE(config$menu$show_dev_tools)) "devtools",
    if (isTRUE(config$tray$enabled)) "tray"
  )
  if (length(features) > 0) build$features <- I(features)

  conf <- list(
    "$schema" = "https://schema.tauri.app/config/2",
    productName = product_name,
    mainBinaryName = app_slug,
    version = version,
    identifier = identifier,
    build = build,
    app = list(
      windows = list(),
      security = list(
        csp = TAURI_CSP,
        dangerousDisableAssetCspModification = I("style-src"),
        capabilities = I(c("shell-pages", "usage-page"))
      )
    ),
    bundle = Filter(Negate(is.null), bundle)
  )
  if (!is.null(updater)) conf$plugins <- list(updater = updater)
  conf
}

#' Write the app's Tauri configuration
#'
#' Writes `conf` to `<output_dir>/src-tauri/tauri.conf.json` as UTF-8,
#' creating `src-tauri/` when it is missing. Values wrapped in [I()] stay
#' JSON arrays; other values of length one become scalars.
#'
#' @param output_dir Character. The generated Tauri project directory.
#' @param conf List from [tauri_conf()].
#' @return The path of the file, invisibly.
#' @keywords internal
write_tauri_conf <- function(output_dir, conf) {
  src_tauri <- fs::path(output_dir, "src-tauri")
  fs::dir_create(src_tauri)
  path <- fs::path(src_tauri, "tauri.conf.json")
  jsonlite::write_json(conf, path, auto_unbox = TRUE, pretty = TRUE)
  invisible(as.character(path))
}

#' Write the app's Cargo.toml
#'
#' Renders `inst/tauri/Cargo.toml.whisker` into `src-tauri/Cargo.toml`, the
#' same way the repository's `inst/tauri/wrapper/Cargo.toml` is rendered, so
#' that for the pinned Tauri the two files are equal. The pinned Tauri gets
#' the pinned `tauri-build` and a copy of the wrapper's `Cargo.lock`, so
#' cargo can build with `--locked`. A later Tauri 2 release gets any
#' `tauri-build` 2 and no lock, since the pinned lock does not fit it.
#'
#' @param output_dir Character. The generated Tauri project directory.
#' @param tauri_version Character. The Tauri version, from
#'   [resolve_tauri_build_version()].
#' @return `TRUE` when it copied `Cargo.lock`, otherwise `FALSE`.
#' @keywords internal
write_cargo_toml <- function(output_dir, tauri_version) {
  pinned <- identical(tauri_version, SHINYTAURI_DEFAULTS$runtime_versions$tauri)
  data <- list(
    tauri_version = tauri_version,
    tauri_build_req = if (pinned) {
      paste0("=", SHINYTAURI_DEFAULTS$tauri_toolchain$build)
    } else {
      "2"
    },
    rust_min_version = RUST_MIN_VERSION
  )
  template <- system.file("tauri", "Cargo.toml.whisker", package = "shinytauri",
                          mustWork = TRUE)
  src_tauri <- fs::path(output_dir, "src-tauri")
  fs::dir_create(src_tauri)
  writeLines(whisker::whisker.render(paste(readLines(template), collapse = "\n"), data),
             fs::path(src_tauri, "Cargo.toml"))

  if (pinned) {
    lock <- system.file("tauri", "wrapper", "Cargo.lock", package = "shinytauri",
                        mustWork = TRUE)
    fs::file_copy(lock, fs::path(src_tauri, "Cargo.lock"), overwrite = TRUE)
  }
  pinned
}

#' Run the Tauri CLI on the generated project
#'
#' Runs `cli` with `args` in `<project_dir>/src-tauri`, where
#' `tauri.conf.json` is. This is the one place the build runs `cargo-tauri`,
#' so tests mock it.
#'
#' A build whose AppImage could not be packed runs once more with `--verbose`.
#' Packing can fail by chance, and Tauri gives the messages of `linuxdeploy`,
#' the tool that packs, only with that option.
#'
#' A build whose disk image could not be made runs once more too. macOS can
#' keep a new disk image busy, for example while it scans it, for longer than
#' Tauri's script waits. The second run uses another name and another place
#' to mount, so the image that the first one left does not matter.
#'
#' @param cli Character. Path to `cargo-tauri`, from [ensure_tauri_cli()].
#' @param args Character vector. The arguments.
#' @param project_dir Character. The generated Tauri project directory.
#' @param env Character vector. The environment for [processx::run()], such
#'   as the one [rust_subprocess_env()] returns. `"current"` passes this R
#'   session's environment.
#' @param verbose Logical. Whether to show the CLI's output as it runs.
#' @return The [processx::run()] result, invisibly. Stops with class
#'   `shinytauri_tauri_cli_failed` when the CLI exits with another status
#'   than 0, naming the command and, when its output was not shown, giving
#'   the last 20 lines of it, without secrets ([mask_secrets()]). A failed
#'   msi gets the hint of [msi_failure_hint()].
#' @keywords internal
run_tauri_cli <- function(cli, args, project_dir, env = "current",
                          verbose = TRUE) {
  run <- function(args) {
    processx::run(cli, args, wd = fs::path(project_dir, "src-tauri"),
                  env = env, echo = verbose, error_on_status = FALSE)
  }
  result <- run(args)
  if (!isTRUE(result$status == 0) && args[1] == "build") {
    if (grepl("failed to run linuxdeploy", result$stderr, fixed = TRUE)) {
      if (verbose) {
        cli::cli_alert_warning(
          "The AppImage could not be packed. Trying once more, with the packing tool's messages."
        )
      }
      args <- append(args, "--verbose", after = 1)
      result <- run(args)
    } else if (grepl("error running bundle_dmg.sh", result$stderr, fixed = TRUE)) {
      if (verbose) {
        cli::cli_alert_warning("The disk image could not be made. Trying once more.")
      }
      result <- run(args)
    }
  }
  if (!isTRUE(result$status == 0)) {
    command <- paste(c(basename(cli), args), collapse = " ")
    cli::cli_abort(c(
      "{.code {command}} failed with exit status {result$status}.",
      if (!verbose) {
        local_r_output_bullets(mask_secrets(result$stderr, env),
                               "Last lines of its output:", n = 20)
      },
      "i" = msi_failure_hint(args, result$stderr),
      "i" = "Fix what it reports, then try again.",
      local_r_verbose_hint(verbose)
    ), class = "shinytauri_tauri_cli_failed")
  }
  invisible(result)
}

#' Write the app's icon set
#'
#' [setup_tauri_project()] has copied the default icons into
#' `src-tauri/icons`. The app icon replaces them as its format allows:
#' * a PNG goes through `cargo-tauri icon`, which writes every size and
#'   format there. A PNG that is not square is padded to a square with
#'   transparency (`--fit contain`), which never crops the logo; without the
#'   option the CLI refuses it.
#' * an `.icns` or `.ico` file is copied over `icon.icns` or `icon.ico`.
#' * any other format changes nothing: [validate_icon()] has already warned.
#'
#' Then, for a build for macOS, `icons.mac`, when it is an `.icns` file, is
#' copied over `icon.icns`, and for a build for Windows, `icons.win`, when it
#' is an `.ico` file, over `icon.ico`. A build for another system does not
#' use them and does not look for them. One that does not exist is left out
#' with a warning of class `shinytauri_config_file_not_found`, and the icon
#' made from the app icon, or the default, stays.
#'
#' @param output_dir Character. The generated Tauri project directory.
#' @param icon Character. Path to the app icon, or `NULL` for the default
#'   icons. A relative path is taken from the working directory, and `~` is
#'   expanded.
#' @param config List. The effective configuration.
#' @param cli Character. Path to `cargo-tauri`, from [ensure_tauri_cli()].
#' @param platform Character vector. The target platforms: `"mac"`, `"win"`
#'   or `"linux"`. Defaults to this system, the only one Tauri builds for.
#' @param verbose Logical. Whether to show the CLI's output.
#' @return The icon folder, invisibly.
#' @keywords internal
write_tauri_icons <- function(output_dir, icon, config, cli,
                              platform = detect_current_platform(),
                              verbose = TRUE) {
  # cargo-tauri runs in src-tauri, with no shell to expand `~`, so it gets
  # absolute paths with `~` expanded: fs::path_abs() alone keeps a leading
  # `~`. path.expand() is R's `~`, the one validate_icon() checked.
  icons_dir <- fs::path_abs(path.expand(fs::path(output_dir, "src-tauri", "icons")))
  fs::dir_create(icons_dir)

  if (!is.null(icon)) {
    icon <- fs::path_abs(path.expand(icon))
    ext <- tolower(tools::file_ext(icon))
    if (ext == "png") {
      dims <- png_dimensions(icon)
      fit <- if (isTRUE(dims[["width"]] != dims[["height"]])) c("--fit", "contain")
      run_tauri_cli(cli, c("icon", icon, "-o", icons_dir, fit),
                    output_dir, verbose = verbose)
    } else if (ext %in% c("icns", "ico")) {
      fs::file_copy(icon, fs::path(icons_dir, paste0("icon.", ext)),
                    overwrite = TRUE)
    }
  }

  # Only a build for that system reads its override, so a Linux build never
  # needs the macOS or Windows file.
  overrides <- list(mac = c(ext = "icns", system = "macOS"),
                    win = c(ext = "ico", system = "Windows"))
  for (p in intersect(names(overrides), platform)) {
    ext <- overrides[[p]][["ext"]]
    path <- config_value(config, c("icons", p))
    if (is.null(path) || !identical(tolower(tools::file_ext(path)), ext)) {
      next
    }
    if (!config_file_exists(path)) {
      from_icon <- !is.null(icon) &&
        tolower(tools::file_ext(icon)) %in% c("png", ext)
      signal_missing_config_file(
        paste0("icons.", p), path,
        consequence = paste("The", overrides[[p]][["system"]], "build uses the",
                            if (from_icon) "app" else "default", "icon instead.")
      )
      next
    }
    fs::file_copy(path.expand(path), fs::path(icons_dir, paste0("icon.", ext)),
                  overwrite = TRUE)
  }
  invisible(as.character(icons_dir))
}
