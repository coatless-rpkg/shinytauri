#' Build a prepared Tauri project for its targets
#'
#' The tail that [build_tauri_app()] and [build_multi_app()] share, run once
#' the project holds its app files and [process_templates()] has run. It
#' writes `src-tauri/Cargo.toml` ([write_cargo_toml()]),
#' `src-tauri/shinytauri-build.json`, which names the Rust version that
#' [run_tauri_app()] builds with again, `tauri.conf.json` with the bundles of
#' [build_bundles()], and the icons ([write_tauri_icons()]). Then it builds
#' each target with [tauri_build_bundles()] into `<output_dir>/dist`, or, for
#' several architectures, into `<output_dir>/dist/<Rust target>`, since the
#' two Mac builds both make `<productName>.app`. The copy of the resources
#' that tauri-build leaves in the shared target folder is deleted before and
#' after each build ([clear_resource_copy()]).
#'
#' A build that makes a Windows installer first checks that the installer can
#' open every file in `resources/` ([check_windows_path_lengths()]).
#'
#' A signed macOS build signs the programs and libraries in `resources/` first
#' ([sign_macos_files()]), and has each built app checked
#' ([check_macos_app()]).
#'
#' With updates on, `dist` also gets the update files with their signatures, and
#' one `latest.json` for all the targets ([write_latest_json()]).
#'
#' @param output_dir Character. The Tauri project directory.
#' @param platform Character. The target platform. The callers have checked
#'   with [check_tauri_build_host()] that it is this system.
#' @param arch Character vector of target architectures.
#' @param signing List from [open_signing()], or `NULL` for an unsigned build.
#' @param update_env Named character vector. The key that signs the updates and
#'   its password, from [resolve_updates()], or `NULL` without updates.
#' @param config List. The effective configuration, or `NULL`.
#' @param verbose Logical whether to show progress.
#' @param identity List. The app's identity, from [tauri_identity()].
#' @param cli Character. Path to `cargo-tauri`, from [ensure_tauri_cli()].
#' @param icon Character. Path to the app icon, or `NULL`.
#' @return The `dist` folder, invisibly. Stops with class
#'   `shinytauri_build_failed`, whose parent is the error of the step that
#'   failed.
#'
#' @keywords internal
build_for_platforms <- function(output_dir, platform, arch, signing = NULL,
                                config = NULL, verbose = TRUE, identity, cli,
                                icon = NULL, update_env = NULL) {
  tryCatch({
    locked <- write_cargo_toml(output_dir, identity$tauri_version)
    jsonlite::write_json(list(rust_version = config$rust$version),
                         fs::path(output_dir, "src-tauri", "shinytauri-build.json"),
                         auto_unbox = TRUE, null = "null")
    bundles <- build_bundles(platform, config)
    if (any(c("nsis", "msi") %in% bundles)) {
      check_windows_path_lengths(output_dir)
    }
    write_tauri_conf(output_dir, tauri_conf(identity$product_name, identity$app_slug,
                                            identity$version, identity$identifier,
                                            config, bundles, signing$conf))
    write_tauri_icons(output_dir, icon, config, cli, platform, verbose = verbose)
    if (identical(signing$platform, "win")) {
      signing <- prepare_windows_signing(output_dir, signing, identity$product_name)
    }
    signs_mac <- identical(signing$platform, "mac")
    if (signs_mac) {
      sign_macos_files(fs::path(output_dir, "resources"), signing, verbose = verbose)
    }

    triples <- unique(vapply(arch, function(a) rust_target_triple(platform, a), ""))
    rust <- rust_toolchain(config$rust$version)
    updates <- isTRUE(config$updates$enabled)
    update_entries <- list()
    for (triple in triples) {
      dest <- if (length(triples) > 1) {
        fs::path(output_dir, "dist", triple)
      } else {
        fs::path(output_dir, "dist")
      }
      if (verbose) cli::cli_alert_info("Building for {.val {triple}}...")
      # tauri-build copies the resources into the shared target folder, and
      # nothing reads that copy. Clear it first, in case a build was killed
      # halfway, and again when the build ends, however it ends. A failed
      # delete only warns, so it never replaces the build's own result.
      target_dir <- cargo_target_dir(identity$tauri_version, triple)
      clear_resource_copy(target_dir, triple)
      update_files <- if (updates) {
        update_file_names(identity$app_slug, identity$version, triple, bundles)
      }
      built <- tryCatch(
        tauri_build_bundles(output_dir, cli, triple, identity$tauri_version, bundles,
                            locked, rust, dest, env = c(signing$env, update_env),
                            update_files = update_files, verbose = verbose),
        finally = clear_resource_copy(target_dir, triple)
      )
      if (signs_mac) {
        for (app in grep("\\.app$", built, value = TRUE)) {
          check_macos_app(app, signing$identity)
        }
      }
      if (updates) {
        address <- update_addresses(config, identity$version)$files
        update_entries <- c(update_entries,
                            update_platforms(dest, triple, update_files, address))
      }
    }
    if (updates) {
      dist <- fs::path(output_dir, "dist")
      write_latest_json(fs::path(dist, "latest.json"), identity$version, update_entries)
      if (verbose) alert_update_files(config, identity$version, dist)
    }
  }, error = function(e) {
    cli::cli_abort("Failed to build Tauri application", parent = e,
                   class = "shinytauri_build_failed")
  })
  invisible(fs::path(output_dir, "dist"))
}

#' The folder of a Tauri bundle
#'
#' tauri-bundler writes each kind of bundle into its own folder under
#' `<target>/<triple>/release/bundle/`.
#'
#' @param kind Character. A bundle from [build_bundles()], such as `"app"` or
#'   `"nsis"`.
#' @return Character. The folder name: `"macos"` for the app, otherwise
#'   `kind` itself.
#' @keywords internal
bundle_folder <- function(kind) {
  switch(kind,
    app = "macos",
    dmg = "dmg",
    nsis = "nsis",
    msi = "msi",
    appimage = "appimage",
    deb = "deb",
    rpm = "rpm"
  )
}

#' The names of a Tauri bundle's files
#'
#' tauri-bundler leaves its work files beside the bundles, such as
#' `dmg/bundle_dmg.sh` and `appimage/<productName>.AppDir/`, so only the
#' names that match are bundles.
#'
#' @inheritParams bundle_folder
#' @return Character. A regular expression for the bundle's file names.
#' @keywords internal
bundle_pattern <- function(kind) {
  switch(kind,
    app = "\\.app$",
    dmg = "\\.dmg$",
    nsis = "-setup\\.exe$",
    msi = "\\.msi$",
    appimage = "\\.AppImage$",
    deb = "\\.deb$",
    rpm = "\\.rpm$"
  )
}

#' Build a Tauri project's bundles for one target and copy them
#'
#' Runs `cargo-tauri build` for `triple` in the target folder that
#' [cargo_target_dir()] gives, then copies the bundles it wrote into `dest`.
#' That folder is shared by every app built with the same Tauri version for
#' the same target, so the bundle folder is deleted first: the bundles of the
#' app built before this one must not reach `dest`. A `.app` folder is
#' copied whole. An update file gets its name in `update_files` and its
#' signature beside it ([copy_update_file()]).
#'
#' @param output_dir Character. The generated Tauri project directory.
#' @param cli Character. Path to `cargo-tauri`, from [ensure_tauri_cli()].
#' @param triple Character. The Rust target, such as
#'   `"aarch64-apple-darwin"`.
#' @param tauri_version Character. The Tauri version, from
#'   [resolve_tauri_build_version()].
#' @param bundles Character vector. The bundles to build, from
#'   [build_bundles()].
#' @param locked Logical. Whether cargo builds with `--locked`, as when
#'   [write_cargo_toml()] copied the lock.
#' @param rust List. The toolchain from [rust_toolchain()].
#' @param dest Character. The folder to copy the bundles into. It is created
#'   when missing.
#' @param env Named character vector of values for the CLI's environment,
#'   such as the signing credentials from [open_signing()], or `NULL`.
#' @param update_files Character vector from [update_file_names()], or `NULL`
#'   without updates.
#' @param verbose Logical. Whether to show the CLI's output.
#' @return Character vector. The paths of the copies in `dest`.
#' @keywords internal
tauri_build_bundles <- function(output_dir, cli, triple, tauri_version, bundles,
                                locked, rust, dest, env = NULL, update_files = NULL,
                                verbose = TRUE) {
  target_dir <- cargo_target_dir(tauri_version, triple)
  bundle_dir <- fs::path(target_dir, triple, "release", "bundle")
  if (fs::dir_exists(bundle_dir)) {
    fs::dir_delete(bundle_dir)
  }

  args <- c("build", "--ci", "--target", triple,
            "--bundles", paste(bundles, collapse = ","),
            if (locked) c("--", "--locked"))
  # `--ci` does not set CI, and the macOS disk image script reads only CI:
  # without CI=true it asks Finder to lay out the window, which waits on a
  # macOS permission prompt or fails. The cost is a plain window layout.
  env <- tauri_cli_env(rust_subprocess_env(rust, target_dir = target_dir),
                       c(CI = "true", env))
  run_tauri_cli(cli, args, output_dir, env = env, verbose = verbose)

  fs::dir_create(dest)
  copied <- character(0)
  for (kind in bundles) {
    folder <- fs::path(bundle_dir, bundle_folder(kind))
    if (kind %in% names(update_files)) {
      copied <- c(copied, copy_update_file(folder, kind, fs::path(dest, update_files[[kind]])))
      # The installer is the update file, and an archive comes with its app.
      if (kind != "app") next
    }
    found <- list.files(folder, pattern = bundle_pattern(kind), full.names = TRUE)
    for (from in found) {
      to <- fs::path(dest, basename(from))
      if (fs::is_dir(from)) {
        fs::dir_copy(from, to, overwrite = TRUE)
      } else {
        fs::file_copy(from, to, overwrite = TRUE)
      }
      copied <- c(copied, as.character(to))
    }
  }
  copied
}
