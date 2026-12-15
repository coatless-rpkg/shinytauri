#' Build a Tauri application
#'
#' Turns an app folder into a Tauri project in `output_dir` and builds its
#' installers with the Tauri CLI. The Rust toolchain, the Tauri CLI and this
#' system's build tools are checked before anything is written. Cargo builds
#' in a folder of the cache that every app with the same Tauri version and
#' target shares, so Tauri's own code compiles once rather than once per app;
#' `cache_clear("cargo-target")` removes it. The copy of the app's resources
#' that each build leaves there is deleted before and after the build. A copy
#' that cannot be deleted gives a warning of class
#' `shinytauri_resource_copy_left` and does not change the build's result.
#'
#' @section What it builds:
#' In this development version:
#' * R and Python Shiny apps under every strategy, `"container"` included:
#'   the app's own image is built from `resources/dockerfiles/Dockerfile` on
#'   the user's machine at first launch, unless `container.image` names one.
#' * An R app under `"bundled"` or `"auto-download"` cannot target Linux,
#'   since portable R has no Linux build: it stops with an error of class
#'   `shinytauri_r_runtime_unsupported`.
#' * A `"bundled"` app gets a copy of the cached portable R or
#'   python-build-standalone, with the app's packages, in
#'   `resources/runtime`. The build stops with an error of class
#'   `shinytauri_build_failed` whose cause has class
#'   `shinytauri_dead_runtime_link` when a link in the cached runtime points
#'   to a file that does not exist, `shinytauri_python_packages_failed` when
#'   pip cannot install a Python app's packages, and
#'   `shinytauri_resource_symlink` when a link under `resources/` points to a
#'   folder or to nothing.
#' * Only for the system it runs on, since Tauri cannot build for another: a
#'   target for another system stops with an error of class
#'   `shinytauri_cross_build`. Each architecture builds in turn.
#' * The app and a disk image (`.dmg`) on macOS, an NSIS installer (`.exe`)
#'   on Windows, and an AppImage on Linux. `build.formats` in `config` adds an
#'   `msi` on Windows, and a `deb` and an `rpm` on Linux; formats of another
#'   system are skipped. They are copied into
#'   `<output_dir>/dist`, or, for several architectures, into
#'   `<output_dir>/dist/<Rust target>`, such as `dist/x86_64-apple-darwin`.
#' * With `updates.enabled`, the files of an update too. See the section on
#'   updates.
#'
#' @section Updates:
#' With `updates.enabled` in `config` (see [enable_auto_updates()]) the app
#' looks for updates, and the build also leaves in `dist`
#' * the update file: the app as `<slug>_<version>_darwin-<arch>.app.tar.gz` on
#'   macOS, and on Windows and Linux the installers themselves, which get such
#'   names too;
#' * its signature, in a `.sig` file beside it;
#' * `latest.json`, in which the installed apps find the new version. For a
#'   release for several systems, join those of each build with
#'   [merge_latest_json()].
#'
#' Such a build needs the key pair from [generate_update_keys()]: the public
#' key in `updates.pubkey`, and the private key and its password in the
#' environment variables `TAURI_SIGNING_PRIVATE_KEY` and
#' `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. It stops before it writes anything when
#' a key is missing (class `shinytauri_update_pubkey_missing` or
#' `shinytauri_update_key_missing`), when the key cannot sign
#' (`shinytauri_update_key_refused`), and when the two are not a pair
#' (`shinytauri_update_key_mismatch`). The key is never written into the
#' project. Any build, also one without updates, stops with class
#' `shinytauri_update_key_in_app` when a file of the app holds a private key.
#'
#' @section Code signing:
#' With `sign = TRUE` the build uses the settings in `signing` and reads
#' certificates and passwords from environment variables, by Tauri's names or
#' by those of electron-builder. No password is written into the project.
#' What is missing stops the build before it writes anything, with a class
#' such as `shinytauri_signing_no_identity`.
#' * On macOS the certificate comes from `CSC_LINK` (a path or base64 text) and
#'   `CSC_KEY_PASSWORD`, or from the keychain. The bundled R or Python is
#'   signed as well. The app is notarized when the credentials for it are set:
#'   `APPLE_ID`, `APPLE_APP_SPECIFIC_PASSWORD` and `APPLE_TEAM_ID`, or
#'   `APPLE_API_KEY_ID`, `APPLE_API_KEY_PATH` and `APPLE_API_ISSUER`. A signed
#'   app runs under Apple's hardened runtime. It can use the camera and the
#'   microphone, but not control other apps.
#' * On Windows it comes from `signing.win`, or from `WIN_CSC_LINK` or
#'   `CSC_LINK`.
#' * On Linux, with `signing.linux.gpg_sign`, the AppImage is signed with the
#'   key that `GPG_KEY` names, and an rpm with the one in
#'   `TAURI_SIGNING_RPM_KEY`. A deb stays unsigned.
#'
#' Without `sign` those variables are ignored. A macOS app then gets an ad-hoc
#' signature, which names nobody but which macOS needs to run it.
#'
#' @param app_dir Character string. Path to the converted Shiny/shinylive application.
#' @param output_dir Character string. Path where the built Tauri app will be saved.
#' @param app_name Character string. Name of the application. If NULL, uses the name of the app_dir directory.
#' @param app_type Character string. Language of the Shiny app: `"r-shiny"`
#'   (default) or `"py-shiny"`. Unlike `export()`, this function does **not**
#'   autodetect the language from source files -- the default `"r-shiny"` is
#'   used when `app_type` is not supplied. Supply `"py-shiny"` explicitly for
#'   Python Shiny applications. The legacy values `"r-shinylive"` /
#'   `"py-shinylive"` are accepted with a deprecation warning and translate to
#'   the canonical language plus `runtime_strategy = "shinylive"`.
#' @param runtime_strategy Character string. Runtime strategy: `"shinylive"`,
#'   `"bundled"`, `"system"`, `"auto-download"`, or `"container"`. Default
#'   `"shinylive"`.
#' @param platform Character vector. Target platforms: "win", "mac", "linux". If NULL, builds for current platform.
#'   The `build.platforms` key of `config` is not read here; [export()]
#'   reads it.
#' @param arch Character vector. Target architectures: "x64", "arm64". If NULL, uses current architecture.
#'   The `build.architectures` key of `config` is not read here; [export()]
#'   reads it.
#' @param icon Character string. Path to application icon file, absolute or
#'   relative to the working directory. A PNG (1024x1024 or larger) serves
#'   every platform; an `.icns` file serves macOS only and an `.ico` file
#'   Windows only.
#'   The `icon` key of `config` is not read here, and its `icons` entries do
#'   not choose the app icon. A build for macOS or Windows still uses
#'   `icons.mac` (an `.icns` file) or `icons.win` (an `.ico` file) for that
#'   system's icon; one that does not exist is left out with a warning.
#' @param sign Logical. Whether to enable code signing for the built application.
#'   Default is FALSE. See the section on code signing. The `signing.sign` key
#'   of `config` is not read here; [export()] reads it.
#' @param config List. Configuration from _shinytauri.yml file (optional). Used for
#'   template variables like window dimensions, port, and app version. File
#'   paths in it, such as `splash.image`, `tray.icon`,
#'   `signing.win.certificate_file` and `installer.license_file`, are used as
#'   given: absolute, or relative to the working directory, like the `icon`
#'   argument. [export()] reads `_shinytauri.yml` itself and first resolves
#'   those paths against the app directory. A splash image or tray icon that
#'   does not exist is left out with a warning; a missing license file stops
#'   the build.
#' @param overwrite Logical. Whether to overwrite existing output directory. Default is FALSE.
#' @param verbose Logical. Whether to display detailed progress information. Default is TRUE.
#'
#' @return The absolute path of `output_dir`, invisibly.
#'
#' @examplesIf interactive()
#' # Compiles the desktop shell with Rust, which takes minutes the first time
#' build_tauri_app(
#'   app_dir = example_app("r"),
#'   output_dir = file.path(tempdir(), "my-app"),
#'   app_name = "My App",
#'   runtime_strategy = "system"
#' )
#'
#' @export
build_tauri_app <- function(app_dir, output_dir, app_name = NULL, app_type = "r-shiny",
                            runtime_strategy = "shinylive", sign = FALSE,
                            platform = NULL, arch = NULL, icon = NULL,
                            config = NULL, overwrite = FALSE, verbose = TRUE) {

  # Validate inputs
  validate_directory_exists(app_dir, "Application directory")
  check_no_update_key(app_dir)

  # Normalize legacy app_type values
  normalized <- normalize_app_type_arg(app_type, runtime_strategy)
  app_type <- normalized$app_type %||% app_type
  runtime_strategy <- normalized$runtime_strategy %||% runtime_strategy

  validate_app_type(app_type)
  validate_runtime_strategy(runtime_strategy)

  if (is.null(app_name)) {
    app_name <- app_dir_name(app_dir)
  }
  validate_app_name(app_name, config = config)

  # Resolve the R pruning flag now: a config built in R skips read_config(),
  # and a bad value must fail before any output is deleted or runtime fetched.
  prune <- resolve_r_prune(config)
  # The update settings likewise, since a bad one would reach the publish block.
  check_update_settings(config)

  if (verbose) {
    cli::cli_h1("Building Tauri application")
    cli::cli_alert_info("App: {.val {app_name}}")
    cli::cli_alert_info("Type: {.val {app_type}}")
    cli::cli_alert_info("Source: {.path {app_dir}}")
    cli::cli_alert_info("Output: {.path {output_dir}}")
  }

  # Set up platform and architecture defaults
  if (is.null(platform)) {
    platform <- detect_current_platform()
  }
  if (is.null(arch)) {
    arch <- detect_current_arch()
  }

  validate_platform(platform)
  validate_arch(arch)

  # Bundled and auto-download native runtimes embed a single platform/arch
  # runtime (or manifest) that would be copied into every installer, so they
  # cannot target multiple platforms or architectures in one build.
  check_single_target(runtime_strategy, platform, arch)

  if (verbose) {
    cli::cli_alert_info("Platform(s): {.val {platform}}")
    cli::cli_alert_info("Architecture(s): {.val {arch}}")
  }

  check_build_strategy(app_type, runtime_strategy, platform)
  front <- tauri_front_steps(platform, arch, config, app_name, sign = sign,
                             container = identical(runtime_strategy, "container"),
                             verbose = verbose)
  platform <- front$platform
  identity <- front$identity
  config <- front$config
  cli <- front$cli
  on.exit(close_signing(front$signing), add = TRUE)

  check_output_dir(output_dir, overwrite, verbose)
  fs::dir_create(output_dir, recurse = TRUE)

  tryCatch({
    setup_tauri_project(output_dir, verbose = verbose)
    copy_app_files(app_dir, output_dir, app_type,
                   runtime_strategy = runtime_strategy, verbose = verbose)
    if (identical(runtime_strategy, "bundled")) {
      embed_bundled_runtime(output_dir, app_type, config, platform[1], arch[1],
                            prune, verbose = verbose)
      check_resource_links(fs::path(output_dir, "resources"))
    }

    process_templates(output_dir, app_name, app_type,
                      runtime_strategy = runtime_strategy,
                      icon = icon, config = config,
                      platform = platform, verbose = verbose)

    build_for_platforms(output_dir, platform, arch, signing = front$signing,
                        config = config, verbose = verbose, identity = identity,
                        cli = cli, icon = icon, update_env = front$update_env)
    validate_build_output(output_dir, build_bundles(platform, config))
  }, error = function(e) {
    # build_for_platforms() has wrapped its own failures already.
    if (inherits(e, "shinytauri_build_failed")) stop(e)
    cli::cli_abort("Failed to build Tauri application", parent = e,
                   class = "shinytauri_build_failed")
  })

  if (verbose) {
    cli::cli_alert_success("Built the Tauri app: {.path {fs::path(output_dir, 'dist')}}")
  }
  invisible(fs::path_abs(output_dir))
}

#' Run the checks that come before a Tauri build writes anything
#'
#' [build_tauri_app()] and [build_multi_app()] both run these steps, in this
#' order, before they write or download anything:
#' * [check_tauri_build_host()], first, so a target for another system stops
#'   with its own error rather than in [rust_target_triple()]. Every
#'   target left is then this system, so repeats are dropped.
#' * [tauri_identity()], then [check_container_settings()] when `container`
#'   is `TRUE`.
#' * [resolve_updates()], whose key [check_update_key()] tries once the Tauri
#'   CLI is there.
#' * `app.author`, normalized once, since [process_templates()] and
#'   [tauri_conf()] both read it and a malformed value should warn once.
#' * `build.formats`, checked again with [check_build_formats()] for a config
#'   that did not come from a file, then [check_msi_limits()] and
#'   [warn_installer_settings()].
#' * [validate_rust_toolchain()] for each target's Rust triple,
#'   [ensure_tauri_cli()] and [validate_platform_build_tools()], which on
#'   Linux also checks the app indicator library when `tray.enabled` is true.
#' * For a signed build, [resolve_signing()] before those three, and
#'   [open_signing()] last. The caller passes the result to [close_signing()]
#'   when it ends.
#'
#' @param platform Character vector. The target platforms.
#' @param arch Character vector. The target architectures.
#' @param config List. The effective configuration, or `NULL`.
#' @param app_name Character. The app's name, or the suite's.
#' @param sign Logical. The build's `sign` argument.
#' @param container Logical. Whether the build has a container app, whose
#'   settings are then checked. Each build says when it has one.
#' @param verbose Logical. Passed to [ensure_tauri_cli()], and whether to name
#'   the formats in `build.formats` that this system does not build.
#' @param call Environment. The call to name in the host and container errors.
#' @return A list: `platform`, the targets without repeats; `identity`, from
#'   [tauri_identity()]; `config`, with `app.author` and `build.formats`
#'   normalized and the public key's text in `updates.pubkey`; `cli`, the path
#'   of the Tauri CLI; `update_env`, the `env` of [resolve_updates()], or `NULL`
#'   without updates; and `signing`, from [open_signing()], or `NULL` for an
#'   unsigned build.
#' @keywords internal
tauri_front_steps <- function(platform, arch, config, app_name, sign = FALSE,
                              container = FALSE, verbose = TRUE,
                              call = rlang::caller_env()) {
  check_tauri_build_host(platform, call = call)
  platform <- unique(platform)

  identity <- tauri_identity(config, app_name)
  if (container) {
    check_container_settings(config, identity$app_slug, call = call)
  }

  updates <- resolve_updates(config, call = call)
  if (!is.null(updates)) config$updates$pubkey <- updates$pubkey
  if (!is.null(config$app$author)) {
    config$app$author <- normalize_app_author(config$app$author)
  }
  if (!is.null(config$build$formats)) {
    config$build$formats <- check_build_formats(config$build$formats)
  }

  bundles <- build_bundles(platform, config)
  skipped <- setdiff(config$build$formats, bundles)
  if (verbose && length(skipped) > 0) {
    cli::cli_alert_info("Skipping {.val {skipped}} of {.field build.formats}: not built on {.val {platform}}")
  }
  check_msi_limits(bundles, app_name, config)
  warn_installer_settings(bundles, app_name, config)
  signing <- if (isTRUE(sign)) resolve_signing(config, platform, call = call)

  triples <- unique(vapply(arch, function(a) rust_target_triple(platform, a), ""))
  validate_rust_toolchain(triples, config)
  cli <- ensure_tauri_cli(verbose)
  if (!is.null(updates)) check_update_key(updates, cli, call = call)
  validate_platform_build_tools(platform, arch = arch,
                                tray = isTRUE(config$tray$enabled))

  list(platform = platform, identity = identity, config = config, cli = cli,
       update_env = updates$env,
       signing = open_signing(signing, verbose = verbose))
}

#' Stop on, or clear, an existing build output folder
#'
#' The overwrite check of [build_tauri_app()] and [build_multi_app()]. A
#' folder that does not exist yet is left alone. An existing one stops the
#' build unless `overwrite` is `TRUE`; then it is deleted, after
#' [assert_safe_to_overwrite()] has refused a protected folder such as the
#' home folder.
#'
#' @param output_dir Character. The build's output folder.
#' @param overwrite Logical. Whether an existing folder may be deleted.
#' @param verbose Logical. Whether to say that the folder is deleted.
#' @param call Environment. The call to name in the error.
#' @return `NULL`, invisibly. Stops with class `shinytauri_output_exists`
#'   when the folder exists and `overwrite` is `FALSE`.
#' @keywords internal
check_output_dir <- function(output_dir, overwrite, verbose = TRUE,
                             call = rlang::caller_env()) {
  if (!fs::dir_exists(output_dir)) {
    return(invisible(NULL))
  }
  if (!overwrite) {
    cli::cli_abort(c(
      "Output directory already exists: {.path {output_dir}}",
      "i" = "Use {.code overwrite = TRUE} to overwrite existing directory"
    ), class = "shinytauri_output_exists", call = call)
  }
  if (verbose) cli::cli_alert_warning("Overwriting existing directory: {.path {output_dir}}")
  assert_safe_to_overwrite(output_dir)
  unlink(output_dir, recursive = TRUE)
  invisible(NULL)
}

#' Stop for a strategy that cannot be built for the target
#'
#' R and Python Shiny apps build under every strategy, `"container"`
#' included. The one rule left is the Linux rule for R runtimes, which
#' [check_r_runtime_platform()] checks.
#'
#' @param app_type Character. `"r-shiny"` or `"py-shiny"`.
#' @param runtime_strategy Character. The runtime strategy.
#' @param platform Character vector. The target platforms.
#' @param call Environment. The call to name in the error.
#' @return `TRUE`, invisibly, when the build can go on. Otherwise stops with
#'   class `shinytauri_r_runtime_unsupported`.
#' @keywords internal
check_build_strategy <- function(app_type, runtime_strategy, platform,
                                 call = rlang::caller_env()) {
  check_r_runtime_platform(app_type, runtime_strategy, platform, call = call)
  invisible(TRUE)
}

#' Stop an R app that would need portable R on Linux
#'
#' The `"bundled"` and `"auto-download"` strategies give an R app a portable
#' R, which has no Linux build. [export()] checks this on every export,
#' built or not, before the app files are prepared;
#' [check_build_strategy()] checks it again for direct callers of
#' [build_tauri_app()].
#'
#' @param app_type Character. `"r-shiny"` or `"py-shiny"`.
#' @param runtime_strategy Character. The runtime strategy.
#' @param platform Character vector. The target platforms.
#' @param call Environment. The call to name in the error.
#' @return `TRUE`, invisibly, when no target needs portable R on Linux.
#'   Otherwise stops with class `shinytauri_r_runtime_unsupported`.
#' @keywords internal
check_r_runtime_platform <- function(app_type, runtime_strategy, platform,
                                     call = rlang::caller_env()) {
  if (identical(app_type, "r-shiny") &&
      runtime_strategy %in% c("bundled", "auto-download") &&
      "linux" %in% platform) {
    cli::cli_abort(c(
      "R apps cannot use the {runtime_strategy} strategy on Linux: portable R has no Linux build.",
      "i" = "Use \"shinylive\", \"system\" or \"container\" on Linux."
    ), class = "shinytauri_r_runtime_unsupported", call = call)
  }
  invisible(TRUE)
}

#' Stop when a target is another system than this one
#'
#' Tauri builds apps only for the system it runs on: it cannot cross-compile.
#' [export()] checks this before anything is converted, and [app_check()]
#' reports it.
#'
#' @param platform Character vector. The target platforms.
#' @param from_config Character vector. The settings that supplied the
#'   targets, from [resolve_build_targets()].
#' @param call Environment. The call to name in the error.
#' @return `TRUE`, invisibly, when every target is this system. Otherwise
#'   stops with class `shinytauri_cross_build`.
#' @keywords internal
check_tauri_build_host <- function(platform, from_config = character(0),
                                   call = rlang::caller_env()) {
  host <- detect_current_platform()
  other <- setdiff(platform, host)
  if (length(other) > 0) {
    cli::cli_abort(c(
      "Cannot build the {.val {other}} target{?s} on {.val {host}}: Tauri builds apps only for the system it runs on.",
      "i" = if ("build.platforms" %in% from_config) {
        "{.field build.platforms} in {.file {CONFIG_FILENAME}} lists {.val {other}}."
      },
      "i" = "Leave {.val {other}} out, for example with {.code platform = \"{host}\"}, and build on that system.",
      "i" = "Or export with {.code build = FALSE} to prepare the app without building it."
    ), class = "shinytauri_cross_build", call = call)
  }
  invisible(TRUE)
}

#' Embed the runtime of a bundled app in its Tauri project
#'
#' Resolves the runtime version once and passes that one value both to
#' [cached_runtime_dir()] and to the embedding, so both name the same
#' runtime. Without `dependencies.r.version` each lookup would ask for the
#' newest portable R. The links of the cached runtime are checked with
#' [check_runtime_links()] before anything is copied. Then
#' [embed_r_runtime()] or [embed_python_runtime()] copies the runtime into
#' `<output_dir>/resources` and installs the app's packages.
#'
#' The packages come from `resources/app/dependencies.json` when its
#' `language` is the app's: for R its `packages` and `repos`, for Python its
#' `requirements`, else its `packages`, and its `index_urls`. Without such a
#' file there are no packages; R's repositories are then
#' `dependencies.r.repos`, then the default, and Python has no index URLs.
#'
#' [embed_python_runtime()] only warns when pip fails. Here
#' [embed_python_or_stop()] turns that warning into an error instead: a
#' bundled app never checks its packages, so it would fail on the user's
#' machine.
#'
#' @param output_dir Character. The generated Tauri project directory.
#' @param app_type Character. `"r-shiny"` or `"py-shiny"`.
#' @param config List. The configuration, or `NULL`.
#' @param platform Character. The target platform.
#' @param arch Character. The target architecture.
#' @param prune Logical. The resolved `dependencies.r.prune`, from
#'   [resolve_r_prune()]. Python ignores it.
#' @param verbose Logical. Whether to show progress.
#' @return The embedded runtime folder, invisibly. Stops with class
#'   `shinytauri_python_packages_failed` when pip fails, carrying pip's
#'   error output.
#' @keywords internal
embed_bundled_runtime <- function(output_dir, app_type, config, platform, arch,
                                  prune, verbose = TRUE) {
  language <- if (identical(app_type, "py-shiny")) "python" else "r"
  version <- resolve_runtime_version(language, config)
  check_runtime_links(cached_runtime_dir(language, version, platform, arch, verbose),
                      language, platform)

  resources <- fs::path(output_dir, "resources")
  manifest_path <- fs::path(resources, "app", "dependencies.json")
  manifest <- if (fs::file_exists(manifest_path)) {
    jsonlite::fromJSON(manifest_path, simplifyVector = FALSE)
  }

  if (identical(language, "python")) {
    packages <- character(0)
    index_urls <- NULL
    if (identical(manifest$language, "python")) {
      packages <- unlist(manifest$requirements %||% manifest$packages)
      index_urls <- unlist(manifest$index_urls)
    }
    return(invisible(embed_python_or_stop(resources, packages, index_urls,
                                          version, platform, arch, verbose)))
  }

  packages <- character(0)
  # Without a dependency manifest, local packages still need a repository
  # for their own dependencies.
  repos <- config$dependencies$r$repos %||%
    SHINYTAURI_DEFAULTS$dependencies$r$repos
  if (identical(manifest$language, "r")) {
    packages <- unlist(manifest$packages)
    repos <- unlist(manifest$repos)
  }
  embed_r_runtime(
    output_dir = resources,
    packages = packages,
    repos = repos,
    version = version,
    platform = platform,
    arch = arch,
    verbose = verbose,
    prune = prune,
    # The packages that export() read, or the entries of a config passed
    # in directly, which embed_r_runtime() reads.
    local_packages = config$dependencies$r$local_packages %||% character(0)
  )
}

#' Embed the bundled Python runtime, and stop when pip fails
#'
#' Calls [embed_python_runtime()], which only warns when pip cannot install
#' the packages, and turns that warning into an error, carrying pip's error
#' output. A bundled app never checks its packages, so it would fail on the
#' user's machine. Other warnings pass through.
#'
#' @param resources Character. The project's `resources` folder.
#' @param packages Character vector. The packages or requirement lines to
#'   install.
#' @param index_urls Character vector of package index URLs, or `NULL`.
#' @param version Character. The Python version.
#' @param platform Character. The target platform.
#' @param arch Character. The target architecture.
#' @param verbose Logical. Whether to show progress.
#' @param call Environment. The call to name in the error.
#' @return What [embed_python_runtime()] returns. Stops with class
#'   `shinytauri_python_packages_failed` when pip fails.
#' @keywords internal
embed_python_or_stop <- function(resources, packages, index_urls, version,
                                 platform, arch, verbose,
                                 call = rlang::caller_env()) {
  # The handler runs deep in the warning's stack, so take the caller now.
  force(call)
  withCallingHandlers(
    embed_python_runtime(
      output_dir = resources,
      packages = packages,
      index_urls = index_urls,
      version = version,
      platform = platform,
      arch = arch,
      verbose = verbose
    ),
    warning = function(w) {
      msg <- cli::ansi_strip(conditionMessage(w))
      if (!startsWith(msg, "Failed to install some Python packages")) {
        return()
      }
      # pip's output is the warning's "x" bullet: the lines after the
      # header, which cli may have wrapped, without the bullet's mark.
      lines <- strsplit(msg, "\n", fixed = TRUE)[[1]][-1]
      pip_err <- paste(trimws(lines), collapse = " ")
      mark <- paste0(cli::symbol$cross, " ")
      if (startsWith(pip_err, mark)) {
        pip_err <- substring(pip_err, nchar(mark) + 1L)
      }
      cli::cli_abort(c(
        "Failed to install some Python packages for the bundled runtime.",
        "x" = "{pip_err}",
        "i" = "Fix the requirements, or install them by hand and build again."
      ), class = "shinytauri_python_packages_failed", call = call)
    }
  )
}

#' The cached runtime a bundled build embeds
#'
#' Installs portable R or python-build-standalone into the cache with
#' [install_r_portable()] or [install_python_standalone()], which skip the
#' archive when it is cached, and returns the folder. The one place the
#' build reaches the installers itself. Each installer fetches the published
#' checksum on every call, so a build fetches it twice: here, and again in
#' [embed_r_runtime()] or [embed_python_runtime()].
#'
#' R's `timeout` option is raised to at least an hour for the call and put
#' back afterwards. Its default of 60 seconds ends the download of a runtime
#' of about 100 MB on a link slower than about 1.7 MB/s. The installers use
#' the option as they find it, so the build raises it here.
#'
#' @param language Character. `"r"` or `"python"`.
#' @param version Character. The runtime version.
#' @param platform Character. The target platform.
#' @param arch Character. The target architecture.
#' @param verbose Logical. Whether to show progress.
#' @return The path of the cached runtime.
#' @keywords internal
cached_runtime_dir <- function(language, version, platform, arch, verbose = TRUE) {
  old <- options(timeout = max(3600, getOption("timeout")))
  on.exit(options(old), add = TRUE)
  if (identical(language, "r")) {
    install_r_portable(version = version, platform = platform, arch = arch,
                       verbose = verbose)
  } else {
    install_python_standalone(version = version, platform = platform,
                              arch = arch, verbose = verbose)
  }
}

#' The symbolic links under a folder
#'
#' @param dir Character. The folder to search, with its subfolders and the
#'   folders whose names start with a dot.
#' @return An `fs_path` vector of the links.
#' @keywords internal
links_under <- function(dir) {
  # Without `all`, links inside dot folders are skipped.
  fs::dir_info(dir, recurse = TRUE, type = "symlink", all = TRUE)$path
}

#' The links under a folder whose target does not exist
#'
#' Each link is followed from its own folder, so a relative target is read
#' against the link's folder, not the working folder.
#'
#' @param dir Character. The folder to search.
#' @return A data frame with one row per dead link: `link`, its path, and
#'   `target`, the target as the link holds it.
#' @keywords internal
dead_links <- function(dir) {
  links <- links_under(dir)
  dead <- links[!fs::file_exists(links)]
  data.frame(link = as.character(dead),
             target = as.character(fs::link_path(dead)),
             stringsAsFactors = FALSE)
}

#' Stop the build when the cached runtime holds dead links
#'
#' The copy into the app follows every link, and a dead one makes it fail.
#' Portable R for macOS links its fontconfig files into CRAN's
#' `R.framework`, so on a Mac without CRAN's R those links are dead.
#'
#' @param runtime_dir Character. The cached runtime, from
#'   [cached_runtime_dir()].
#' @param language Character. `"r"` or `"python"`.
#' @param platform Character. The target platform.
#' @return `TRUE`, invisibly, when no link is dead. Otherwise stops with
#'   class `shinytauri_dead_runtime_link`, naming at most 10 links and their
#'   targets.
#' @keywords internal
check_runtime_links <- function(runtime_dir, language, platform) {
  dead <- dead_links(runtime_dir)
  if (nrow(dead) == 0) {
    return(invisible(TRUE))
  }
  label <- if (identical(language, "r")) "R" else "Python"
  abort_bad_links(
    paste0("These links in the cached ", label,
           " runtime point to files that do not exist on this machine."),
    dead$link, dead$target,
    if (identical(language, "r") && identical(platform, "mac")) {
      c("i" = "Install R from CRAN (https://cloud.r-project.org/bin/macosx/) so they resolve, then build again.")
    },
    class = "shinytauri_dead_runtime_link"
  )
}

#' Stop the build when a link under the resources folder cannot be copied
#'
#' Tauri leaves out a link to a folder without a word and stops at a dead
#' link; a link to a file becomes a copy of the file.
#'
#' @param resources_dir Character. The project's `resources` folder.
#' @return `TRUE`, invisibly, when every link points to a file. Otherwise
#'   stops with class `shinytauri_resource_symlink`, naming at most 10 links
#'   and their targets.
#' @keywords internal
check_resource_links <- function(resources_dir) {
  links <- links_under(resources_dir)
  bad <- links[!fs::file_exists(links) | fs::is_dir(links)]
  if (length(bad) == 0) {
    return(invisible(TRUE))
  }
  abort_bad_links(
    "These links in the app's resources point to a folder or to nothing: Tauri leaves out a linked folder and cannot copy a dead link.",
    as.character(bad), as.character(fs::link_path(bad)),
    c("i" = "Replace each link with the file or folder it should point to, then build again."),
    class = "shinytauri_resource_symlink"
  )
}

#' Stop a Windows build when its installer could not open a resource
#'
#' makensis and WiX open each resource by the path that tauri-cli gives
#' them, `<project>/src-tauri/../resources/<file>`. Neither opens a path of
#' 260 characters or more, whatever Windows' long path setting. A bundled
#' Python runtime holds files 145 characters deep in `resources`, so a project
#' folder of about 100 characters is enough. Without this check the build
#' would fail only after Rust had compiled the app, with one line from
#' makensis.
#'
#' tauri-cli runs in the folder that processx gives it, which
#' [normalizePath()] has made absolute, on Windows with long names for short
#' ones and links followed, so the check measures that form too.
#'
#' @param project_dir Character. The Tauri project directory.
#' @param limit Integer. The longest path the installer builders open:
#'   Windows' `MAX_PATH`, 260, less the character that ends the string.
#' @return `TRUE`, invisibly, when every path fits. Otherwise stops with
#'   class `shinytauri_windows_path_too_long`. Its `paths` field holds the
#'   paths that are too long, longest first. Its `room` field is the length of
#'   the longest project folder path that fits them all.
#' @keywords internal
check_windows_path_lengths <- function(project_dir, limit = 259L) {
  project <- normalizePath(project_dir, winslash = "/", mustWork = TRUE)
  prefix <- file.path(project, "src-tauri", "..", "resources", "")
  files <- list.files(fs::path(project, "resources"), recursive = TRUE,
                      all.files = TRUE, no.. = TRUE)
  paths <- paste0(prefix, files)
  long <- paths[nchar(paths) > limit]
  if (length(long) == 0) {
    return(invisible(TRUE))
  }
  long <- long[order(nchar(long), decreasing = TRUE)]
  longest <- long[[1]]
  room <- limit - (nchar(longest) - nchar(project))
  # No folder is shorter than one such as C:/a, of 4 characters.
  advice <- if (room >= 4) {
    c("i" = "The project folder {.path {project}} is {nchar(project)} characters long.",
      "i" = "Build in a folder whose path is at most {room} characters long, then build again.")
  } else {
    c("i" = "These files are too long for any folder. Shorten their names or the names of the folders that hold them, then build again.")
  }
  cli::cli_abort(c(
    "The Windows installer cannot open a file whose path is {limit + 1} characters or longer.",
    "x" = "{length(long)} file{?s} in the app's resources {?is/are} too long. The longest is {nchar(longest)} characters: {.path {longest}}",
    advice
  ), class = "shinytauri_windows_path_too_long", paths = long, room = room)
}

#' Stop with a list of links
#'
#' @param header Character. The first line, plain text: cli reads it as a
#'   template, so it must not hold a path.
#' @param links,targets Character vectors. Each link and its target.
#' @param hint Named character vector. The `"i"` bullets after the list.
#' @param class Character. The error class.
#' @param call Environment. The call to name in the error.
#' @return Does not return: stops with `class`.
#' @keywords internal
abort_bad_links <- function(header, links, targets, hint, class,
                            call = rlang::caller_env()) {
  n <- min(length(links), 10L)
  # Each bullet reads its paths from variables, so cli never takes a brace
  # in a path for code.
  bullets <- sprintf("{.path {links[[%d]]}} -> {.path {targets[[%d]]}}",
                     seq_len(n), seq_len(n))
  names(bullets) <- rep("x", n)
  more <- length(links) - n
  cli::cli_abort(c(
    header,
    bullets,
    if (more > 0) c("i" = "...and {more} more."),
    hint
  ), class = class, call = call)
}

#' Delete the resource copy in a shared cargo target folder
#'
#' tauri-build copies the project's resources into
#' `<target_dir>/<triple>/release/resources` on every build. The bundler
#' reads the project, and [run_tauri_app()] points the binary at the project,
#' so nothing reads that copy, and with a bundled runtime it is large.
#'
#' A copy that cannot be deleted, for example because a virus scanner or
#' the Windows indexer holds one of its files, gives a warning of class
#' `shinytauri_resource_copy_left` whose `path` field names the copy and
#' whose parent is the error from the delete. It never stops the build or
#' replaces the build's own result or error.
#'
#' @param target_dir Character. The target folder, from [cargo_target_dir()].
#' @param triple Character. The Rust target.
#' @return The path of the copy, invisibly.
#' @keywords internal
clear_resource_copy <- function(target_dir, triple) {
  copy <- fs::path(target_dir, triple, "release", "resources")
  if (fs::dir_exists(copy)) {
    tryCatch(fs::dir_delete(copy), error = function(e) {
      cli::cli_warn(c(
        "Could not delete the copy of the app's resources in {.path {copy}}.",
        "i" = "Nothing reads that copy, so the build is not affected.",
        "i" = "The next build tries again, or delete the folder yourself."
      ), parent = e, class = "shinytauri_resource_copy_left", path = copy)
    })
  }
  invisible(copy)
}
