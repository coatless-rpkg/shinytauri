#' Resolve the platforms and architectures to build for
#'
#' The `platform` and `arch` arguments of [export()] win over
#' `build.platforms` and `build.architectures` in `_shinytauri.yml`, which
#' win over the platform and architecture of the build machine. Each argument
#' replaces only its own list, and repeated values are dropped. The result is
#' checked as [build_tauri_app()] checks its arguments, so an invalid value
#' stops the export before anything is converted or built.
#'
#' @param platform,arch Character vectors or `NULL`. The arguments.
#' @param config List. The effective configuration.
#' @return A list with the character vectors `platform` and `arch`, and
#'   `from_config`, the settings that supplied them (`"build.platforms"`,
#'   `"build.architectures"`, both or neither), for error messages.
#' @keywords internal
resolve_build_targets <- function(platform, arch, config) {
  from_config <- c(
    if (is.null(platform) && !is.null(config$build$platforms)) "build.platforms",
    if (is.null(arch) && !is.null(config$build$architectures)) "build.architectures"
  )
  platform <- unique(platform %||% config$build$platforms %||% detect_current_platform())
  arch <- unique(arch %||% config$build$architectures %||% detect_current_arch())
  validate_platform(platform)
  validate_arch(arch)
  list(platform = platform, arch = arch, from_config = from_config %||% character(0))
}

#' Stop when a runtime strategy cannot build every target
#'
#' The `bundled` and `auto-download` strategies embed a runtime, or a
#' manifest for one, for a single platform and architecture, and it would
#' be packaged into every installer. A build that uses either one needs a
#' single target. [export()] checks this before anything is copied;
#' [build_tauri_app()] and [build_multi_app()] check it again for
#' direct callers.
#'
#' @param strategies Character vector. The runtime strategy of the app, or
#'   of each app in a suite.
#' @param platform,arch Character vectors. The resolved targets.
#' @param apps List or `NULL`. A suite's `apps` entries, in the order of
#'   `strategies`, to name the app in the error.
#' @param from_config Character vector. The settings that supplied the
#'   targets, from [resolve_build_targets()].
#' @return Invisibly `TRUE`. Stops with an error of class
#'   `shinytauri_single_target` otherwise.
#' @keywords internal
check_single_target <- function(strategies, platform, arch, apps = NULL,
                                from_config = character(0)) {
  single <- which(strategies %in% c("bundled", "auto-download"))
  if (length(single) == 0 || (length(platform) <= 1 && length(arch) <= 1)) {
    return(invisible(TRUE))
  }
  strategy <- strategies[[single[1]]]
  app_id <- apps[[single[1]]]$id
  # Name a setting only when it supplied more than one value.
  fields <- intersect(
    c(if (length(platform) > 1) "build.platforms",
      if (length(arch) > 1) "build.architectures"),
    from_config
  )
  cli::cli_abort(c(
    "The {.val {strategy}} strategy supports only one platform and architecture per build.",
    "i" = if (is.null(app_id)) {
      "It embeds a {.val {platform[1]}}/{.val {arch[1]}} runtime that would be packaged into every installer."
    } else {
      "App {.val {app_id}} embeds a single-platform runtime that would be packaged into every installer."
    },
    "i" = if (length(fields) > 0) {
      "The targets come from {.field {fields}} in {.file _shinytauri.yml}."
    },
    "i" = "Build each target separately, or use the {.val system}, {.val container}, or {.val shinylive} strategy for multi-platform builds."
  ), class = "shinytauri_single_target")
}

#' Convert a Shiny app to the shinylive format
#'
#' Dispatches to the R or Python shinylive converter based on language.
#' @param appdir Character. Source Shiny app directory.
#' @param destdir Character. Export destination.
#' @param app_type Character. `"r-shiny"` or `"py-shiny"`.
#' @param verbose Logical.
#' @return Character. Path to the converted shinylive app.
#' @keywords internal
convert_app_to_shinylive <- function(appdir, destdir, app_type, verbose = TRUE) {
  if (verbose) cli::cli_alert_info("Converting to shinylive format...")
  shinylive_dir <- fs::path(destdir, "shinylive-app")

  if (app_type == "r-shiny") {
    convert_shiny_to_shinylive(appdir = appdir, output_dir = shinylive_dir,
                               overwrite = TRUE, verbose = verbose)
  } else {
    convert_py_to_shinylive(appdir = appdir, output_dir = shinylive_dir,
                            overwrite = TRUE, verbose = verbose)
  }
}

#' Give an exported shinylive page the app's name as its title
#'
#' The window shows the page's title. shinylive gives every page the title
#' "Shiny App", and the app's own title stays inside the page's frame.
#'
#' @param page Character. Path to the page, an `index.html`.
#' @param title Character. The app's name.
#' @return `page`, invisibly. A page without shinylive's title stays as it is.
#' @keywords internal
title_shinylive_page <- function(page, title) {
  if (!fs::file_exists(page)) return(invisible(page))
  html <- readLines(page, encoding = "UTF-8", warn = FALSE)
  from <- "<title>Shiny App</title>"
  if (any(grepl(from, html, fixed = TRUE))) {
    to <- paste0("<title>", whisker::whisker.escape(enc2utf8(title)), "</title>")
    at <- regexpr(from, html, fixed = TRUE)
    regmatches(html, at) <- to
    writeLines(enc2utf8(html), page, useBytes = TRUE)
  }
  invisible(page)
}

#' Prepare native Shiny app files for packaging
#'
#' Copies the app source into `destdir/shiny-app/`, detects package
#' dependencies, and writes the runtime and dependency manifests that the
#' build and the app read.
#'
#' @inheritParams convert_app_to_shinylive
#' @param runtime_strategy Character. Resolved runtime strategy.
#' @param platform,arch Character. Target platform / architecture.
#' @param config List. Effective merged configuration.
#' @param dependencies List or `NULL`. The app's dependencies when the caller
#'   has resolved them already, as [resolve_app_dependencies()] returns them.
#'   `NULL` resolves them here.
#' @return List with elements `converted_app` (path) and
#'   `dependencies` (NULL or the resolved dep info).
#' @keywords internal
prepare_native_app_files <- function(appdir, destdir, app_type, runtime_strategy,
                                     platform, arch, config, verbose = TRUE,
                                     dependencies = NULL) {
  if (verbose) cli::cli_alert_info("Preparing application files...")

  app_copy_dir <- fs::path(destdir, "shiny-app")
  copy_dir_contents(appdir, app_copy_dir)

  dep_info <- dependencies %||%
    resolve_app_dependencies(appdir, app_type, runtime_strategy, config)
  if (!is.null(dep_info) && length(dep_info$packages) > 0) {
    if (verbose) {
      cli::cli_alert_info("Detected {length(dep_info$packages)} {dep_info$language} package dependencies")
      cli::cli_alert_info("Packages: {paste(dep_info$packages, collapse = ', ')}")
    }
    manifest <- generate_dependency_manifest(
      packages = dep_info$packages,
      language = dep_info$language,
      repos = dep_info$repos,
      index_urls = dep_info$index_urls,
      # The local packages that export() read into the config.
      local_packages = local_r_package_names(config$dependencies$r$local_packages),
      requirements = dep_info$requirements,
      bioconductor = dep_info$bioconductor
    )
    writeLines(manifest, fs::path(app_copy_dir, "dependencies.json"))
  }

  if (runtime_strategy == "auto-download") {
    write_runtime_manifest(app_copy_dir, app_type, platform, arch, config,
                           verbose = verbose)
  }

  list(converted_app = app_copy_dir, dependencies = dep_info)
}

#' Write a runtime-manifest.json for the auto-download strategy
#'
#' @param app_dir Character vector. The folders of the apps that share it.
#' @keywords internal
write_runtime_manifest <- function(app_dir, app_type, platform, arch, config,
                                   verbose = TRUE) {
  resolved_platform <- platform[1] %||% detect_current_platform()
  resolved_arch <- arch[1] %||% detect_current_arch()

  if (grepl("^r-", app_type)) {
    version <- resolve_runtime_version("r", config)
    manifest <- generate_runtime_manifest(version = version,
                                          platform = resolved_platform,
                                          arch = resolved_arch)
    if (verbose) cli::cli_alert_info("Runtime manifest written for R {version}")
  } else {
    version <- resolve_runtime_version("python", config)
    pbs <- resolve_python_pbs(version)
    manifest <- generate_python_runtime_manifest(version = version,
                                                 platform = resolved_platform,
                                                 arch = resolved_arch,
                                                 release_date = pbs$release)
    if (verbose) cli::cli_alert_info("Runtime manifest written for Python {version}")
  }

  for (path in fs::path(app_dir, "runtime-manifest.json")) writeLines(manifest, path)
}
