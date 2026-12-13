#' Write the app's pages, settings and assets into the Tauri project
#'
#' Drops config files that do not exist, checks the tray icon, validates the
#' slug, normalizes the author, computes the template variables, writes the
#' Dockerfile and its entrypoint with the app's packages into
#' `resources/dockerfiles/` for a single app with the container strategy,
#' naming the entrypoint's hash in the Dockerfile's last line
#' ([write_entrypoint_hash()]), and
#' copies the brand assets and the installer license. It then writes the
#' shell pages into `ui/` ([write_shell_pages()]) and
#' `resources/shinytauri.json` ([write_shinytauri_json()]), with the brand
#' it is given, or else the one that [resolve_brand_yml()] finds. A suite
#' writes its pages, the launcher among them, and its settings too. A suite
#' with a container app gets its Dockerfile from [copy_suite_dockerfile()],
#' which [build_multi_app()] calls.
#'
#' @param output_dir Character. The generated Tauri project directory.
#' @param app_name Character application display name
#' @param app_type Character application type
#' @param runtime_strategy Character resolved runtime strategy
#' @param icon Character path to icon file or NULL
#' @param config List of configuration values from config file (optional)
#' @param sign Logical whether the build is signed. Not used yet, since
#'   signing is not supported.
#' @param is_multi_app Logical whether the project is a multi-app suite
#' @param apps_manifest List of the suite's app manifest entries, or NULL
#' @param platform Character vector of target platforms, used to check that
#'   the tray can read its icon (see [check_tray_icon()]). `NULL` means the
#'   current platform.
#' @param verbose Logical whether to show progress
#' @param suite_root Character or `NULL`. A suite's root, the folder that
#'   holds its `_shinytauri.yml`, where [resolve_brand_yml()] looks for the
#'   suite's brand first. Unused for a single app.
#' @param brand A parsed `_brand.yml` for the shell's pages, or `NULL` to read
#'   the one the build holds (see [resolve_brand_yml()]). A suite passes its
#'   own, read from its source folders, or an empty list when it has none.
#' @keywords internal
process_templates <- function(output_dir, app_name, app_type,
                              runtime_strategy = "shinylive",
                              icon = NULL, config = NULL, sign = FALSE,
                              is_multi_app = FALSE, apps_manifest = NULL,
                              platform = NULL, verbose = TRUE,
                              suite_root = NULL, brand = NULL) {
  if (verbose) cli::cli_alert_info("Processing Tauri templates...")

  # export() has already dropped missing files. This catches a config passed
  # straight to build_tauri_app(), whose paths are relative to the working
  # directory, before the templates refer to a file that is never copied.
  config <- drop_missing_config_files(config)
  check_tray_icon(config, icon, platform)

  app_slug <- config$app$slug %||% slugify(app_name)
  validate_slug(app_slug)

  # Both package.json and main.js read app.author; normalize it once so a
  # malformed value warns a single time.
  if (!is.null(config$app$author)) {
    config$app$author <- normalize_app_author(config$app$author)
  }

  backend_module <- resolve_backend_module(app_type, runtime_strategy)

  brand <- brand %||% resolve_brand_yml(output_dir, is_multi_app,
                                        suite_root = suite_root,
                                        apps = config$apps)

  template_vars <- generate_template_variables(
    app_name = app_name, app_slug = app_slug, app_type = app_type,
    runtime_strategy = runtime_strategy, icon = icon,
    backend_module = backend_module, brand = brand, config = config,
    is_multi_app = is_multi_app, apps_manifest = apps_manifest
  )

  # A suite's Dockerfile is built by build_multi_app(), from its container apps.
  if (runtime_strategy == "container" && !is_multi_app) {
    # The bundle carries resources/, and the wrapper builds the image from
    # this folder. The manifest came with the app, which copy_app_files()
    # put in resources/app.
    dockerfile_dir <- fs::path(output_dir, "resources", "dockerfiles")
    copy_and_bake_dockerfiles(
      output_dir, app_type, config = config, verbose = verbose,
      dest_dir = dockerfile_dir,
      dependency_file = fs::path(output_dir, "resources", "app", "dependencies.json")
    )
    write_entrypoint_hash(dockerfile_dir)
  }

  copy_brand_assets(output_dir, icon, config,
                    apps = if (is_multi_app) config$apps)
  copy_installer_license(output_dir, config)

  write_shell_pages(output_dir, template_vars)
  write_shinytauri_json(output_dir, template_vars, platform)

  if (verbose) cli::cli_alert_success("Processed Tauri templates")
}

#' Resolve the active _brand.yml for template rendering
#'
#' A single app's brand file is `resources/app/_brand.yml`, where
#' [copy_app_files()] puts the app. A suite reads `_brand.yml` at its root,
#' then the one in its first app's source folder, the first `apps` entry's
#' `path` resolved against the root with [resolve_config_path()]. With
#' neither, the pages get the default colours. That brand styles the
#' launcher, and the startup page of each app without a `_brand.yml` of its
#' own. [export_multi_app()] reads the brands itself and passes the suite's
#' to [process_templates()], so this lookup serves direct callers. Without a
#' root, the root is skipped and the first app's `path` is read as given,
#' which [export()] has already made absolute. A file that does not parse
#' warns ([read_brand_yml()]) and the next one is read.
#'
#' @param output_dir Character. The generated Tauri project directory.
#' @param is_multi_app Logical whether the project is a multi-app suite.
#' @param suite_root Character or `NULL`. The suite's root, the folder that
#'   holds its `_shinytauri.yml`.
#' @param apps List or `NULL`. The suite's `apps` entries.
#' @return List with brand settings, or `NULL` for the default colours.
#' @keywords internal
resolve_brand_yml <- function(output_dir, is_multi_app, suite_root = NULL,
                              apps = NULL) {
  if (!is_multi_app) {
    return(read_brand_yml(fs::path(output_dir, "resources", "app")))
  }
  if (!is.null(suite_root)) {
    brand <- read_brand_yml(suite_root)
    if (!is.null(brand)) return(brand)
  }
  first_app <- if (length(apps) > 0) apps[[1]][["path"]]
  if (is.null(first_app)) return(NULL)
  if (!is.null(suite_root)) {
    first_app <- resolve_config_path(first_app, suite_root)
  }
  read_brand_yml(first_app)
}

#' Copy the Dockerfile for the container strategy and add the app's dependencies
#'
#' @param output_dir Character. Destination build directory.
#' @param app_type Character. Application type (e.g. `"r-shiny"`, `"py-shiny"`).
#' @param config List of configuration values from the config file, or NULL.
#'   Used to resolve the runtime version that is written into the `ARG` default
#'   line of the copied Dockerfile.
#' @param manifests List of parsed dependency files to install, or `NULL` to
#'   read `dependency_file`.
#' @param verbose Logical. Whether to show progress messages.
#' @param dest_dir Character. The folder the Dockerfile and its entrypoint
#'   are copied into. [process_templates()] passes
#'   `<output_dir>/resources/dockerfiles`.
#' @param dependency_file Character. The app's package manifest, passed on to
#'   [bake_dockerfile_dependencies()]. [process_templates()] passes
#'   `<output_dir>/resources/app/dependencies.json`.
#' @keywords internal
copy_and_bake_dockerfiles <- function(output_dir, app_type, config = NULL,
                                      manifests = NULL, verbose = TRUE,
                                      dest_dir = fs::path(output_dir, "dockerfiles"),
                                      dependency_file = fs::path(output_dir, "src", "app", "dependencies.json")) {
  dockerfile_name <- if (grepl("^r-", app_type)) "r-shiny" else "py-shiny"
  dockerfile_src <- system.file("dockerfiles", dockerfile_name, package = "shinytauri")

  if (!fs::dir_exists(dockerfile_src)) {
    cli::cli_warn("Dockerfile not found for app type: {.val {dockerfile_name}}")
    return(invisible(NULL))
  }

  fs::dir_create(dest_dir, recurse = TRUE)
  for (f in list.files(dockerfile_src, full.names = TRUE)) {
    fs::file_copy(f, fs::path(dest_dir, basename(f)), overwrite = TRUE)
  }

  # Rewrite the ARG default to the resolved runtime version so the baked
  # image tag encodes the version and avoids cache collisions.
  dockerfile_path <- fs::path(dest_dir, "Dockerfile")
  df_lines <- readLines(dockerfile_path)
  if (grepl("^r-", app_type)) {
    ver <- resolve_runtime_version("r", config %||% list())
    df_lines <- sub("^(ARG R_VERSION=).*", paste0("\\1", ver), df_lines)
  } else {
    ver <- resolve_runtime_version("python", config %||% list())
    minor <- sub("^(\\d+\\.\\d+).*", "\\1", ver)
    df_lines <- sub("^(ARG PY_VERSION=).*", paste0("\\1", minor), df_lines)
  }
  writeLines(df_lines, dockerfile_path)

  bake_dockerfile_dependencies(output_dir, dest_dir, config = config,
                               manifests = manifests,
                               dependency_file = dependency_file)

  if (verbose) cli::cli_alert_success("Copied Dockerfile for container strategy")
}

#' Append app-specific package installs to the Dockerfile
#'
#' Writes system dependencies (via the Posit Package Manager sysreqs API and
#' `config$dependencies$system_packages`) and R/Python package installs into
#' the image at build time so container launch does not have to
#' compile/install packages on the user's machine.
#'
#' For R apps the base image is `rocker/r-ver`, which pre-wires P3M
#' binaries; packages are therefore installed via `install.packages()`.
#' Bioconductor packages install from Package Manager's Linux builds of
#' their release (see [bioc_p3m_repo_url()]).
#'
#' A suite passes the dependency files of its container apps as `manifests`.
#' The image installs the packages, repositories and index addresses of all of
#' them, once each.
#'
#' @param output_dir Character. The build directory.
#' @param dockerfile_dest Character. The folder that holds the `Dockerfile`.
#' @param config List of configuration values from the config file, or NULL.
#'   Its `dependencies$system_packages` are installed too.
#' @param manifests List of parsed dependency files, or `NULL` to read
#'   `dependency_file`.
#' @param dependency_file Character. The app's package manifest. Nothing is
#'   added when it does not exist or lists no packages.
#' @keywords internal
bake_dockerfile_dependencies <- function(output_dir, dockerfile_dest, config = NULL,
                                         manifests = NULL,
                                         dependency_file = fs::path(output_dir, "src", "app", "dependencies.json")) {
  if (is.null(manifests)) {
    if (!fs::file_exists(dependency_file)) return(invisible(NULL))
    manifests <- list(jsonlite::fromJSON(dependency_file, simplifyVector = FALSE))
  }
  if (length(manifests) == 0) return(invisible(NULL))

  merged <- merge_dependency_sets(manifests)
  pkgs <- merged$packages
  if (length(pkgs) == 0) return(invisible(NULL))

  dockerfile_path <- fs::path(dockerfile_dest, "Dockerfile")
  dockerfile_lines <- readLines(dockerfile_path)

  if (merged$language == "r") {
    repos <- unlist(merged$repos)
    bioc_releases <- stats::na.omit(bioc_repo_release(repos))

    # Gather system deps: Posit sysreqs API + the config escape hatch. The
    # service is asked for the package names of the Ubuntu release the image
    # is built on: rocker/r-ver builds each R version on one, and the
    # Dockerfile names the R version.
    release <- rocker_ubuntu_release(dockerfile_r_version(dockerfile_lines))
    sys <- query_sysreqs(c("shiny", pkgs), "ubuntu", release,
                         bioc_release = if (length(bioc_releases) > 0) bioc_releases[[1]])
    sys <- unique(c(sys, config$dependencies$system_packages))

    if (length(sys) > 0) {
      sys_line <- paste0(
        "RUN apt-get update && apt-get install -y --no-install-recommends ",
        "-o Dpkg::Options::=--force-confold ",
        paste(sys, collapse = " "),
        " && rm -rf /var/lib/apt/lists/*"
      )
      dockerfile_lines <- c(
        dockerfile_lines, "", "# System libraries for R packages", sys_line
      )
    }

    # rocker/r-ver + P3M binaries: install via install.packages(). CRAN
    # packages come from the image's own CRAN repository, which serves Linux
    # binaries; other configured repositories, such as an r-universe, are
    # added to it. Bioconductor packages come from Package Manager's Linux
    # builds of the release, for the image's Ubuntu release, which the RUN
    # line reads from /etc/os-release.
    extra_repos <- grep("^https?://(cloud|cran)\\.r-project\\.org/?$",
                        repos, value = TRUE, invert = TRUE)
    is_bioc <- is_bioc_repo_url(extra_repos)
    extra_repos[is_bioc] <- bioc_p3m_repo_url(extra_repos[is_bioc])
    repos_arg <- if (length(extra_repos) > 0) {
      paste0(", repos = c(getOption('repos'), ",
             paste0("'", extra_repos, "'", collapse = ", "), ")")
    } else {
      ""
    }
    # install.packages() only warns when a package does not install, and R
    # still exits with status 0, so the build would make an image the app
    # cannot start from, and every launch would reuse it. The code ends by
    # quitting with status 1, naming the packages that are not installed,
    # which fails the build.
    pkg_vector <- paste0("c(", paste0("'", pkgs, "'", collapse = ", "), ")")
    r_line <- paste0(
      if (any(is_bioc)) "RUN . /etc/os-release && " else "RUN ",
      "R -e \"install.packages(", pkg_vector, repos_arg, "); ",
      "missing <- setdiff(", pkg_vector, ", rownames(installed.packages())); ",
      "if (length(missing)) { message('Packages that did not install: ', ",
      "paste(missing, collapse = ', ')); quit(save = 'no', status = 1) }\""
    )
    dockerfile_lines <- c(dockerfile_lines, "", "# App-specific R packages", r_line)

  } else if (merged$language == "python") {
    # No system-requirements auto-detection for Python; honour the config escape hatch
    sys <- unique(c(character(0), config$dependencies$system_packages))

    if (length(sys) > 0) {
      sys_line <- paste0(
        "RUN apt-get update && apt-get install -y --no-install-recommends ",
        "-o Dpkg::Options::=--force-confold ",
        paste(sys, collapse = " "),
        " && rm -rf /var/lib/apt/lists/*"
      )
      dockerfile_lines <- c(
        dockerfile_lines, "", "# System libraries for Python packages", sys_line
      )
    }

    # Quote each argument, since a spec's environment marker holds spaces
    # and quotes.
    pip_args <- c(pip_index_args(merged$index_urls),
                  unlist(merged$requirements %||% manifests[[1]]$packages))
    pip_line <- paste0("RUN pip install --no-cache-dir ",
                       paste(shQuote(pip_args, type = "sh"), collapse = " "))
    dockerfile_lines <- c(dockerfile_lines, "", "# App-specific Python packages", pip_line)
  }

  writeLines(dockerfile_lines, dockerfile_path)
}

#' R version of a Dockerfile's rocker/r-ver image
#'
#' @param lines Character vector. The Dockerfile's lines.
#' @return Character. The version in `ARG R_VERSION=`, or else in the tag of
#'   `FROM rocker/r-ver:`, or `NULL` when it names neither.
#' @keywords internal
dockerfile_r_version <- function(lines) {
  for (pattern in c("^ARG R_VERSION=(\\S+)", "^FROM rocker/r-ver:([^$[:space:]]+)")) {
    hit <- regmatches(lines, regexec(pattern, lines))
    hit <- Filter(function(m) length(m) == 2, hit)
    if (length(hit) > 0) return(hit[[1]][[2]])
  }
  NULL
}

#' Ubuntu release that rocker/r-ver builds an R version on
#'
#' rocker/r-ver builds each R version on the Ubuntu LTS release that was
#' current when that R came out: 20.04 up to R 4.2.1, 22.04 from R 4.2.2,
#' 24.04 from R 4.4.2 and 26.04 from R 4.6.2 (rocker-versioned2's
#' `build/args/history.tsv`). A version with fewer parts, such as `"4.5"`,
#' is a tag for the newest R of that series. `"latest"`, a version this table
#' does not reach and one that cannot be read take the newest release here.
#'
#' @param r_version Character. The R version in the image's tag, or `NULL`.
#' @return Character. The Ubuntu release, such as `"26.04"`.
#' @keywords internal
rocker_ubuntu_release <- function(r_version) {
  firsts <- c("20.04" = "0.0.0", "22.04" = "4.2.2", "24.04" = "4.4.2", "26.04" = "4.6.2")
  newest <- names(firsts)[[length(firsts)]]
  parts <- strsplit(r_version %||% "", ".", fixed = TRUE)[[1]]
  if (length(parts) == 0 || length(parts) > 3 || !all(grepl("^[0-9]+$", parts))) {
    return(newest)
  }
  parts <- c(parts, rep("999", 3 - length(parts)))
  version <- numeric_version(paste(parts, collapse = "."))
  names(firsts)[[max(which(version >= numeric_version(firsts)))]]
}

#' Copy branding assets into the build
#'
#' Copies the app icon (to [icon_asset_path()]) and the tray icon (to
#' [tray_icon_file()]) under `resources/`, so they land in
#' `resources/assets/`. The splash image goes to `ui/assets/splash-image.png`
#' and, for a multi-app suite, each app's launcher icon to `ui/` joined with
#' [app_icon_asset()], that is `ui/assets/apps/<id>.<ext>`: the shell
#' pages load both relative to themselves, and cannot reach `resources/`.
#' The folders are created as needed. The paths are used as given: [export()]
#' has resolved them against the app directory, and [process_templates()]
#' has dropped optional files that do not exist.
#'
#' @param output_dir Character. The generated Tauri project directory.
#' @param icon Character path to the app icon, or `NULL`.
#' @param config List. The effective configuration.
#' @param apps List or `NULL`. The `apps` entries of a multi-app suite.
#' @keywords internal
copy_brand_assets <- function(output_dir, icon, config, apps = NULL) {
  resources <- fs::path(output_dir, "resources")
  copy_asset <- function(from, to) {
    fs::dir_create(fs::path_dir(to))
    fs::file_copy(from, to, overwrite = TRUE)
  }

  if (!is.null(icon)) {
    copy_asset(icon, fs::path(resources, icon_asset_path(icon)))
  }

  splash_image <- config$splash$image
  if (!is.null(splash_image)) {
    copy_asset(splash_image, fs::path(output_dir, "ui", "assets", "splash-image.png"))
  }

  tray_icon <- config$tray$icon
  if (!is.null(tray_icon)) {
    copy_asset(tray_icon,
               fs::path(resources, "assets", tray_icon_file(tray_icon, icon)))
  }

  for (app in apps) {
    asset <- app_icon_asset(app)
    if (!is.null(asset)) {
      copy_asset(app[["icon"]], fs::path(output_dir, "ui", asset))
    }
  }
}

#' File name of the tray icon in the build
#'
#' [copy_brand_assets()] copies `tray.icon` into `resources/assets/` under
#' this name. The file keeps its own name unless that is the name of the app
#' icon's copy (see [icon_asset_path()]), ignoring case. Then it gets a
#' `tray-` prefix, so that neither copy replaces the other: every platform's
#' build takes its icon from the app icon's copy.
#'
#' @param tray_icon Character. Path to the tray icon.
#' @param icon Character path to the app icon, or `NULL`.
#' @return Character. The file name of the copy in `resources/assets/`.
#' @keywords internal
tray_icon_file <- function(tray_icon, icon = NULL) {
  name <- basename(tray_icon)
  if (!is.null(icon) && tolower(name) == basename(icon_asset_path(icon))) {
    name <- paste0("tray-", name)
  }
  name
}

#' Warn when the tray cannot read its icon on a target platform
#'
#' The tray shows `tray.icon`, or else the app icon. `main.js` loads the file
#' with Electron's `nativeImage`, which reads PNG and JPEG files on every
#' platform and ICO files only on Windows, and cannot read an `.icns` file.
#' Where it cannot read the file, the tray shows a default icon instead. When
#' the tray is enabled, this warns about the target platforms where that
#' happens, judging the file by its extension.
#'
#' @param config List. The effective configuration.
#' @param icon Character path to the app icon, or `NULL`.
#' @param platform Character vector of target platforms (`"mac"`, `"win"`,
#'   `"linux"`), or `NULL` for the current platform.
#' @return Invisibly, the target platforms where the tray cannot read the
#'   file, or `character(0)`.
#' @keywords internal
check_tray_icon <- function(config, icon, platform = NULL) {
  tray_icon <- config$tray$icon
  file <- tray_icon %||% icon
  if (!isTRUE(config$tray$enabled) || is.null(file)) {
    return(invisible(character(0)))
  }

  platform <- platform %||% detect_current_platform()
  ext <- tolower(tools::file_ext(file))
  readable <- ext %in% c("png", "jpg", "jpeg") | (ext == "ico" & platform == "win")
  unreadable <- platform[!readable]
  if (length(unreadable) > 0) {
    cli::cli_warn(c(
      if (is.null(tray_icon)) {
        "The tray cannot read the app icon on {.val {unreadable}}: {.path {file}}"
      } else {
        "The tray cannot read the {.field tray.icon} file on {.val {unreadable}}: {.path {file}}"
      },
      "i" = "Electron reads tray icons from PNG and JPEG files, and from ICO files only on Windows.",
      "i" = "The tray shows a default icon there instead. Set {.field tray.icon} to a PNG file to show your own."
    ), class = "shinytauri_tray_icon_unsupported")
  }
  invisible(unreadable)
}

#' Copy the Windows installer license into the build
#'
#' electron-builder runs inside the generated project, so the file named by
#' `installer.license_file` is copied to [installer_license_path()], which
#' `build_nsis_config()` references as the NSIS `license`. [export()] has
#' already resolved the path against the app directory; a config passed
#' directly to [build_tauri_app()] uses paths relative to the working
#' directory. A plain-text copy is passed through [add_utf8_bom()] so NSIS
#' reads it as UTF-8.
#'
#' @param output_dir Character. The Tauri project directory.
#' @param config List. The effective configuration.
#' @return Invisibly, the path of the copy, or `NULL` when no license is set.
#' @keywords internal
copy_installer_license <- function(output_dir, config) {
  license_file <- config$installer$license_file
  if (is.null(license_file)) {
    return(invisible(NULL))
  }
  if (!fs::is_file(license_file)) {
    cli::cli_abort(c(
      "License file not found: {.path {license_file}}",
      "i" = "In {.file _shinytauri.yml}, {.field installer.license_file} is relative to the app directory",
      "i" = "In a {.arg config} passed to {.fn build_tauri_app}, it must be absolute or relative to the working directory"
    ))
  }
  dest <- fs::path(output_dir, installer_license_path(license_file))
  fs::dir_create(fs::path_dir(dest))
  fs::file_copy(license_file, dest, overwrite = TRUE)
  if (identical(tools::file_ext(dest), "txt")) {
    add_utf8_bom(dest)
  }
  invisible(dest)
}

#' Mark a UTF-8 text file with a byte order mark
#'
#' NSIS reads a license text file that has no byte order mark in the build
#' machine's ANSI code page, so UTF-8 text with characters such as the
#' copyright sign, curly quotes or accented letters shows up garbled in the
#' installer. electron-builder converts only localized `license_<lang>`
#' files. This prepends the UTF-8 byte order mark when the file is valid
#' UTF-8 with some non-ASCII content, and leaves ASCII files, files that
#' already start with a byte order mark, other encodings such as Latin-1,
#' and files containing NUL bytes (such as UTF-16) unchanged.
#'
#' @param path Character. Path to the text file, rewritten in place.
#' @return Invisibly, `TRUE` when the byte order mark was added.
#' @keywords internal
add_utf8_bom <- function(path) {
  bytes <- readBin(path, "raw", n = file.size(path))
  bom <- as.raw(c(0xef, 0xbb, 0xbf))
  has_bom <- length(bytes) >= 3L && identical(bytes[1:3], bom)
  # Check for NUL bytes before rawToChar(), which cannot hold them.
  add <- !has_bom &&
    !any(bytes == as.raw(0L)) &&
    any(bytes > as.raw(0x7f)) &&
    validUTF8(rawToChar(bytes))
  if (add) {
    writeBin(c(bom, bytes), path)
  }
  invisible(add)
}
