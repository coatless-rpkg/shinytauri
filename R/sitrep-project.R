#' Project Situation Report
#'
#' Checks whether a directory holds a Tauri project made by
#' [build_tauri_app()] or [export()] (the `tauri-app` folder of an export)
#' and diagnoses common project-related issues. It only reads the project:
#' it never writes to it and never goes online.
#'
#' A project with `resources/apps-manifest.json` is a multi-app suite. Its
#' manifest must pass the checks the app makes when it reads the file, and
#' each app it lists needs its files: a native or container app its folder
#' under `resources/`, a shinylive app its `index.html` in the shared site,
#' which needs its `shinylive` folder. The launcher page and each listed
#' icon must be in `ui/`.
#'
#' @param project_dir Character. Path to the project directory. Default is current directory.
#' @param verbose Logical. Whether to print detailed output. Default is TRUE.
#'
#' @return Invisibly returns a list with project diagnostic information:
#'   `issues` and `recommendations`, and
#'   * `project_dir`, the absolute path checked;
#'   * `is_tauri_project`, `TRUE` when both `src-tauri/tauri.conf.json` and
#'     `resources/shinytauri.json` exist;
#'   * `tauri_conf`: `exists`, `valid`, and the `product_name` and
#'     `identifier` it sets, or `NULL`;
#'   * `cargo_toml`: `exists`, and the `tauri_version` that
#'     `src-tauri/Cargo.toml` asks for, or `NULL`;
#'   * `shinytauri_json`: `exists`, `valid`, and the `backend` it names, or
#'     `NULL`;
#'   * `app_files`: `exists`, `TRUE` when `resources/app` holds files, and
#'     `type`, `"shinylive"` when it holds `index.html`, else `"native"`.
#'     For a suite, `exists` is `TRUE` and `type` is `"suite"`: a manifest
#'     that does not pass and each app whose files are missing are issues;
#'   * `suite`: for a suite, `apps`, the ids of the apps its manifest lists,
#'     or none when the manifest does not pass. For a single app, `NULL`;
#'   * `ui`: `missing`, the shell pages missing from `ui/`, the launcher
#'     page among them for a suite;
#'   * `runtime`: `strategy`, the `runtime_strategy` that `shinytauri.json`
#'     names, or `NULL`; `executable`, the Rscript or Python interpreter that
#'     a `bundled` R or Python app carries in `resources/runtime`, or `NULL`;
#'     `manifest`, the `resources/app/runtime-manifest.json` of an
#'     `auto-download` app, or `NULL`; and `links`, the links under
#'     `resources/` that point to nothing or to a folder, relative to the
#'     project. A missing runtime or library, a manifest the app cannot use,
#'     and each such link are issues. A suite's runtimes are checked for
#'     each language with a `bundled` app and in the folder of each
#'     `auto-download` app, and its `executable` and `manifest` are `NULL`;
#'   * `container`: for a `container` project, or a suite with a container
#'     app, `image`, the image the app runs; `label`, the first 12
#'     characters of the SHA-256 of `resources/dockerfiles/Dockerfile` when
#'     the app builds its own image, or `NULL`; and `engine`, the
#'     `container_engine` it names, or `NULL`.
#'     For any other project, `NULL`. An engine other than `docker` or
#'     `podman`, each container setting the build would refuse and, when the
#'     app builds its own image, a missing Dockerfile or entrypoint are
#'     issues;
#'   * `dist`: `files`, the bundles in `dist/`, relative to it. An empty
#'     `dist/` is not an issue.
#'
#' @examples
#' \donttest{
#' # Check the current directory for a shinytauri project
#' sitrep_tauri_project()
#'
#' # Check a specific directory
#' sitrep_tauri_project(tempdir())
#' }
#'
#' @export
sitrep_tauri_project <- function(project_dir = ".", verbose = TRUE) {
  # Expand `~` with R's `~`, as run_tauri_app() does.
  project_dir <- fs::path_abs(path.expand(project_dir))
  if (verbose) {
    cli::cli_h1("Project Report")
    cli::cli_alert_info("Checking directory: {.path {project_dir}}")
  }

  results <- new_sitrep_results(list(
    project_dir = project_dir,
    is_tauri_project = FALSE,
    tauri_conf = list(exists = FALSE, valid = FALSE, product_name = NULL, identifier = NULL),
    cargo_toml = list(exists = FALSE, tauri_version = NULL),
    shinytauri_json = list(exists = FALSE, valid = FALSE, backend = NULL),
    app_files = list(exists = FALSE, type = NULL),
    suite = NULL,
    ui = list(missing = character(0)),
    runtime = list(strategy = NULL, executable = NULL, manifest = NULL, links = character(0)),
    container = NULL,
    dist = list(files = character(0))
  ))

  if (!fs::dir_exists(project_dir)) {
    results$issues <- "Project directory does not exist"
    if (verbose) cli::cli_alert_danger("Directory does not exist: {.path {project_dir}}")
  } else {
    results <- check_tauri_project(results, project_dir, verbose)
  }

  if (length(results$issues) > 0) {
    results$recommendations <- "Create the project again with build_tauri_app() or export()"
  }

  if (verbose) {
    if (results$is_tauri_project) {
      cli::cli_alert_success("This appears to be a shinytauri project")
    } else {
      cli::cli_alert_info("This does not appear to be a shinytauri project")
    }
    if (length(results$issues) > 0) {
      cli::cli_alert_warning("Found {length(results$issues)} issue{?s}")
      cli::cli_h2("Recommendations")
      for (rec in results$recommendations) {
        cli::cli_alert_info("{rec}")
      }
    }
  }

  invisible(results)
}

#' Check the files of a generated Tauri project
#'
#' The checks of [sitrep_tauri_project()] for a folder that exists. A folder
#' without both `src-tauri/tauri.conf.json` and `resources/shinytauri.json`
#' is not a shinytauri project, which is an issue. When it has neither, its
#' other files are not checked. When it has one, they are. A folder with
#' `resources/apps-manifest.json` is checked as a suite.
#'
#' @param results List. The results from [new_sitrep_results()] to fill in.
#' @param project_dir Character. The absolute path of the folder.
#' @param verbose Logical. Whether to print what it finds.
#' @return `results`, with the fields and issues filled in.
#' @keywords internal
check_tauri_project <- function(results, project_dir, verbose) {
  conf <- read_project_json(fs::path(project_dir, "src-tauri", "tauri.conf.json"))
  settings <- read_project_json(fs::path(project_dir, "resources", "shinytauri.json"))

  not_project <- "Not a shinytauri project: no src-tauri/tauri.conf.json or resources/shinytauri.json"
  if (!conf$exists && !settings$exists) {
    results$issues <- not_project
    if (verbose) {
      cli::cli_alert_danger("Neither {.file src-tauri/tauri.conf.json} nor {.file resources/shinytauri.json} found")
    }
    return(results)
  }
  # run_tauri_app() needs both files, so a project with one is not runnable.
  results$is_tauri_project <- conf$exists && settings$exists
  if (!results$is_tauri_project) {
    results$issues <- not_project
  }

  # tauri.conf.json
  results$tauri_conf <- list(
    exists = conf$exists,
    valid = conf$valid,
    product_name = json_string(conf$content, "productName"),
    identifier = json_string(conf$content, "identifier")
  )
  if (conf$exists && !conf$valid) {
    results$issues <- c(results$issues, "src-tauri/tauri.conf.json is not valid JSON")
  }
  if (verbose) {
    report_project_json("src-tauri/tauri.conf.json", conf)
    if (!is.null(results$tauri_conf$product_name)) {
      cli::cli_alert_info("Product name: {results$tauri_conf$product_name}")
    }
    if (!is.null(results$tauri_conf$identifier)) {
      cli::cli_alert_info("Identifier: {results$tauri_conf$identifier}")
    }
  }

  # Cargo.toml
  cargo_toml <- fs::path(project_dir, "src-tauri", "Cargo.toml")
  has_cargo_toml <- unname(fs::file_exists(cargo_toml))
  results$cargo_toml <- list(
    exists = has_cargo_toml,
    tauri_version = if (has_cargo_toml) cargo_toml_tauri_version(cargo_toml)
  )
  if (verbose) {
    if (!results$cargo_toml$exists) {
      cli::cli_alert_warning("src-tauri/Cargo.toml: Not found")
    } else if (is.null(results$cargo_toml$tauri_version)) {
      cli::cli_alert_warning("src-tauri/Cargo.toml: Found, without a Tauri version")
    } else {
      cli::cli_alert_success("src-tauri/Cargo.toml: Found (Tauri {results$cargo_toml$tauri_version})")
    }
  }

  # shinytauri.json
  results$shinytauri_json <- list(
    exists = settings$exists,
    valid = settings$valid,
    backend = json_string(settings$content, "backend")
  )
  if (settings$exists && !settings$valid) {
    results$issues <- c(results$issues, "resources/shinytauri.json is not valid JSON")
  }
  if (verbose) {
    report_project_json("resources/shinytauri.json", settings)
    if (!is.null(results$shinytauri_json$backend)) {
      cli::cli_alert_info("Backend: {results$shinytauri_json$backend}")
    }
  }

  # A suite lists its apps in apps-manifest.json.
  manifest <- fs::path(project_dir, "resources", "apps-manifest.json")
  suite <- if (fs::file_exists(manifest)) read_suite_manifest(manifest)

  # The app, or a suite's apps
  if (!is.null(suite)) {
    results <- check_suite_app_files(results, project_dir, suite, verbose)
  } else {
    app_dir <- fs::path(project_dir, "resources", "app")
    if (holds_files(app_dir)) {
      type <- if (fs::file_exists(fs::path(app_dir, "index.html"))) "shinylive" else "native"
      results$app_files <- list(exists = TRUE, type = type)
      if (verbose) cli::cli_alert_success("App files: {type} app found in resources/app")
    } else {
      results$issues <- c(results$issues, "resources/app holds no app files")
      if (verbose) cli::cli_alert_danger("App files: none in resources/app")
    }
  }

  # The shell pages, and a suite's launcher
  pages <- c("lifecycle.html", "bridge.js", "usage.html",
             if (!is.null(suite)) "launcher.html")
  missing <- pages[!fs::file_exists(fs::path(project_dir, "ui", pages))]
  results$ui <- list(missing = missing)
  if (length(missing) > 0) {
    results$issues <- c(results$issues, paste0("ui/", missing, " is missing"))
    if (verbose) cli::cli_alert_danger("Shell pages: missing {.file {paste0('ui/', missing)}}")
  } else if (verbose) {
    cli::cli_alert_success("Shell pages: Found")
  }

  # A suite's launcher icons
  if (!is.null(suite)) {
    results <- check_suite_icons(results, project_dir, suite, verbose)
  }

  # The runtime, and the links Tauri cannot copy
  results <- check_project_runtime(results, project_dir, settings$content, verbose,
                                   suite = suite)

  # The container image and settings
  container <- if (is.null(suite)) {
    identical(json_string(settings$content, "backend"), "container")
  } else {
    any(vapply(suite$apps, function(app) app$kind == "container", logical(1)))
  }
  if (container) {
    results <- check_project_container(results, project_dir, settings$content, verbose)
  }

  # The bundles, reported only
  results$dist <- list(files = dist_bundles(fs::path(project_dir, "dist")))
  if (verbose) {
    n <- length(results$dist$files)
    if (n > 0) {
      cli::cli_alert_success("dist: {n} bundle{?s}")
    } else {
      cli::cli_alert_info("dist: no bundles yet")
    }
  }

  results
}

#' Check a project's runtime and the links under its resources
#'
#' For a `native-r` or `native-py` project, `bundled` needs the runtime in
#' `resources/runtime` with its library ([check_bundled_runtime()]), and
#' `auto-download` needs a runtime manifest the app can use
#' ([check_runtime_manifest()]). A suite's runtimes are checked for each of
#' its apps instead ([check_suite_runtimes()]). In every project, a link
#' under `resources/` that points to nothing or to a folder is an issue:
#' Tauri cannot copy the one and leaves out the other.
#'
#' @inheritParams check_tauri_project
#' @param settings The parsed `resources/shinytauri.json`, or `NULL`.
#' @param suite The suite's manifest from [read_suite_manifest()], or `NULL`
#'   for a single app.
#' @return `results`, with `runtime` filled in and an issue for each failure.
#' @keywords internal
check_project_runtime <- function(results, project_dir, settings, verbose,
                                  suite = NULL) {
  backend_config <- if (is.list(settings)) settings$backend_config
  strategy <- json_string(backend_config, "runtime_strategy")
  language <- switch(json_string(settings, "backend") %||% "",
                     "native-r" = "r", "native-py" = "python")
  resources <- fs::path(project_dir, "resources")

  found <- list(executable = NULL, manifest = NULL, issues = character(0))
  if (!is.null(suite)) {
    found$issues <- check_suite_runtimes(resources, suite$apps, verbose)
  } else if (!is.null(language) && identical(strategy, "bundled")) {
    found <- check_bundled_runtime(resources, language)
    if (verbose && !is.null(found$executable)) {
      cli::cli_alert_success("Bundled runtime: {.path {found$executable}}")
    }
  } else if (!is.null(language) && identical(strategy, "auto-download")) {
    found <- check_runtime_manifest(resources, language, verbose)
  }

  links <- character(0)
  link_issues <- character(0)
  if (fs::dir_exists(resources)) {
    dead <- dead_links(resources)$link
    to_folders <- links_under(resources)
    to_folders <- as.character(to_folders[fs::is_dir(to_folders)])
    links <- as.character(fs::path_rel(c(dead, to_folders), project_dir))
    link_issues <- paste(links, c(rep("is a link to nothing", length(dead)),
                                  rep("is a link to a folder", length(to_folders))))
  }

  issues <- c(found$issues, link_issues)
  if (verbose) {
    for (issue in issues) cli::cli_alert_danger("{issue}")
  }
  results$runtime <- list(strategy = strategy, executable = found$executable,
                          manifest = found$manifest, links = links)
  results$issues <- c(results$issues, issues)
  results
}

#' Check a container project's image and settings
#'
#' With no `backend_config.container_image`, the wrapper builds the app's own
#' image from `resources/dockerfiles`, so `Dockerfile` and `entrypoint.sh`
#' must be there. `container_engine`, when set, must be `docker` or `podman`,
#' and the image, tag, volumes, env and slug must pass
#' [container_settings_problems()]. Each failure is an issue.
#'
#' @inheritParams check_tauri_project
#' @param settings The parsed `resources/shinytauri.json`, or `NULL`.
#' @return `results`, with `container` filled in and an issue for each
#'   failure.
#' @keywords internal
check_project_container <- function(results, project_dir, settings, verbose) {
  backend_config <- if (is.list(settings)) settings$backend_config
  setting <- function(key) if (is.list(backend_config)) backend_config[[key]]
  image <- setting("container_image")
  engine <- setting("container_engine")

  issues <- character(0)
  label <- NULL
  if (is_unset_setting(image)) {
    dockerfiles <- fs::path(project_dir, "resources", "dockerfiles")
    files <- c("Dockerfile", "entrypoint.sh")
    missing <- files[!fs::file_exists(fs::path(dockerfiles, files))]
    issues <- sprintf("resources/dockerfiles/%s is missing", missing)
    # The wrapper labels the image with this.
    if (!"Dockerfile" %in% missing) {
      label <- substr(unname(tools::sha256sum(fs::path(dockerfiles, "Dockerfile"))), 1L, 12L)
    }
  }

  if (!is_unset_setting(engine) &&
      !(rlang::is_string(engine) && engine %in% SHINYTAURI_DEFAULTS$valid_container_engines)) {
    shown <- if (rlang::is_string(engine)) engine else jsonlite::toJSON(engine, auto_unbox = TRUE)
    issues <- c(issues, paste("backend_config.container_engine must be docker or podman, not", shown))
  }

  problems <- container_settings_problems(
    image = image,
    tag = setting("container_tag"),
    volumes = setting("container_volumes"),
    env = setting("container_env"),
    app_slug = setting("app_slug")
  )
  # As plain text, without the console's colours and links.
  issues <- c(issues, vapply(problems, function(p) {
    cli::ansi_strip(cli::format_inline(p$message[[1]], .envir = p$env))
  }, character(1)))

  image_name <- project_container_image(backend_config)
  if (verbose) {
    detail <- if (is.null(label)) "" else paste0(" (label ", label, ")")
    cli::cli_alert_info("Container image: {image_name}{detail}")
    for (issue in issues) cli::cli_alert_danger("{issue}")
  }
  results$container <- list(image = image_name, label = label,
                            engine = if (rlang::is_string(engine) && nzchar(engine)) engine)
  results$issues <- c(results$issues, issues)
  results
}

#' The image a container project runs
#'
#' As the wrapper names it: a configured `container_image` as given
#' when it holds `@` or a `:` after its last `/`, and otherwise with
#' `:<container_tag>` added; without one, the app's own image,
#' `shinytauri/<app_slug>:<container_tag>`. The tag is `latest` when unset.
#' With no slug, the own image is named for the app type: `r-shiny` (also
#' when the type is unset), `py-shiny`, or `r-py-shiny` for any other.
#'
#' @param backend_config The `backend_config` of `shinytauri.json`, or
#'   `NULL`.
#' @return Character. The image's name.
#' @keywords internal
project_container_image <- function(backend_config) {
  image <- json_string(backend_config, "container_image")
  tag <- json_string(backend_config, "container_tag")
  if (is_unset_setting(tag)) tag <- "latest"
  if (!is_unset_setting(image)) {
    if (grepl("@", image, fixed = TRUE) || grepl(":[^/]*$", image)) {
      return(image)
    }
    return(paste0(image, ":", tag))
  }
  slug <- json_string(backend_config, "app_slug")
  if (is_unset_setting(slug)) {
    type <- json_string(backend_config, "app_type") %||% ""
    slug <- if (type %in% c("", "r-shiny")) {
      "r-shiny"
    } else if (identical(type, "py-shiny")) {
      "py-shiny"
    } else {
      "r-py-shiny"
    }
  }
  paste0("shinytauri/", slug, ":", tag)
}

#' Check the runtime a bundled project carries
#'
#' R needs an Rscript that [find_bundled_rscript()] finds in
#' `resources/runtime/R` and the `library` folder beside it; Python needs an
#' interpreter that [find_bundled_python()] finds in
#' `resources/runtime/Python` and its `lib/python/site-packages` folder.
#'
#' @param resources Character. The project's `resources` folder.
#' @param language Character. `"r"` or `"python"`.
#' @return `list(executable, issues)`: the Rscript or interpreter, or `NULL`,
#'   and one issue for each missing part.
#' @keywords internal
check_bundled_runtime <- function(resources, language) {
  if (identical(language, "r")) {
    dir <- "runtime/R"
    executable <- find_bundled_rscript(fs::path(resources, dir))
    what <- "Rscript"
    library <- "library"
  } else {
    dir <- "runtime/Python"
    executable <- find_bundled_python(fs::path(resources, dir))
    what <- "Python interpreter"
    library <- "lib/python/site-packages"
  }
  label <- paste0("resources/", dir)
  list(executable = executable, issues = c(
    if (is.null(executable)) paste(label, "holds no", what),
    if (!fs::dir_exists(fs::path(resources, dir, library))) {
      paste0(label, "/", library, " is missing")
    }
  ))
}

#' Find the interpreter in a bundled Python runtime
#'
#' Looks where the wrapper looks, in the same order: for each folder E in
#' `runtime_dir`, by name, `E/python/bin/<exe>`, `E/python/bin/python`,
#' `E/python/<exe>`, `E/bin/<exe>`, `E/bin/python`, `E/<exe>` and
#' `E/install/bin/<exe>`; then `runtime_dir/bin/<exe>`. `<exe>` is
#' `python.exe` on Windows and `python3` elsewhere.
#'
#' @param runtime_dir Character. The `resources/runtime/Python` folder.
#' @return The interpreter's path, or `NULL` when there is none.
#' @keywords internal
find_bundled_python <- function(runtime_dir) {
  exe <- if (identical(detect_current_platform(), "win")) "python.exe" else "python3"
  forms <- c(file.path("python", "bin", exe), file.path("python", "bin", "python"),
             file.path("python", exe), file.path("bin", exe),
             file.path("bin", "python"), exe, file.path("install", "bin", exe))
  # By name, as the wrapper sorts them.
  folders <- sort(list.dirs(runtime_dir, full.names = TRUE, recursive = FALSE),
                  method = "radix")
  candidates <- c(unlist(lapply(folders, fs::path, forms)),
                  fs::path(runtime_dir, "bin", exe))
  found <- candidates[fs::file_exists(candidates)]
  if (length(found) > 0) fs::path(found[[1]])
}

#' Check the runtime manifest of an auto-download project
#'
#' `resources/<folder>/runtime-manifest.json` must parse and hold
#' `schema_version` `"2"`, the backend's `language`, an `https`
#' `download_url` and an `install_path`. A manifest without `sha256` is not
#' an issue, but the app cannot check the download, which `verbose` reports.
#'
#' @param resources Character. The project's `resources` folder.
#' @param language Character. `"r"` or `"python"`, from the backend.
#' @param verbose Logical. Whether to print what it finds.
#' @param folder Character. The app's folder under `resources/`: `"app"`
#'   for a single app, `"apps/<id>"` for a suite's app.
#' @return `list(manifest, issues)`: the parsed manifest, or `NULL` when it
#'   is missing or does not parse, and one issue for each failure.
#' @keywords internal
check_runtime_manifest <- function(resources, language, verbose, folder = "app") {
  label <- paste0("resources/", folder, "/runtime-manifest.json")
  json <- read_project_json(fs::path(resources, folder, "runtime-manifest.json"))
  if (!json$exists) {
    return(list(manifest = NULL, issues = paste(label, "is missing")))
  }
  if (!json$valid) {
    return(list(manifest = NULL, issues = paste(label, "is not valid JSON")))
  }

  manifest <- json$content
  url <- json_string(manifest, "download_url")
  install_path <- json_string(manifest, "install_path")
  issues <- c(
    if (!identical(json_string(manifest, "schema_version"), MANIFEST_SCHEMA_VERSION)) {
      paste0('schema_version is not "', MANIFEST_SCHEMA_VERSION, '"')
    },
    if (!identical(json_string(manifest, "language"), language)) {
      paste0('language is not "', language, '"')
    },
    if (is.null(url) || !grepl("^https://", url, ignore.case = TRUE)) {
      "download_url is not an https URL"
    },
    if (is.null(install_path) || !nzchar(install_path)) "install_path is missing"
  )
  if (verbose) {
    report_project_json(label, json)
    sha256 <- json_string(manifest, "sha256")
    if (is.null(sha256) || !nzchar(sha256)) {
      cli::cli_alert_info("The runtime manifest has no sha256; the download will not be verified.")
    }
  }
  list(manifest = manifest, issues = if (length(issues) > 0) paste0(label, ": ", issues))
}

#' Check a suite's manifest and the files of its apps
#'
#' Each problem [read_suite_manifest()] finds in
#' `resources/apps-manifest.json` is an issue. So is each app whose files
#' are missing: the folder of a native or container app, which must hold
#' files, and the `index.html` of a shinylive app in the shared site; and the
#' site's `shinylive` folder, which every shinylive app loads.
#'
#' @inheritParams check_tauri_project
#' @param suite The suite's manifest from [read_suite_manifest()].
#' @return `results`, with `app_files` and `suite` filled in and an issue
#'   for each failure.
#' @keywords internal
check_suite_app_files <- function(results, project_dir, suite, verbose) {
  ids <- vapply(suite$apps, function(app) app$id, character(1))
  issues <- sprintf("resources/apps-manifest.json: %s", suite$problems)
  for (app in suite$apps) {
    if (!is.null(app$folder)) {
      if (!holds_files(fs::path(project_dir, "resources", app$folder))) {
        issues <- c(issues, sprintf('resources/%s holds no app files (app "%s")',
                                    app$folder, app$id))
      }
    } else {
      index <- paste0("resources/", suite$site, "/", app$subdir, "/index.html")
      if (!fs::file_exists(fs::path(project_dir, index))) {
        issues <- c(issues, sprintf('%s is missing (app "%s")', index, app$id))
      }
    }
  }
  if (!is.null(suite$site)) {
    shared <- paste0("resources/", suite$site, "/shinylive")
    if (!fs::dir_exists(fs::path(project_dir, shared))) {
      issues <- c(issues, paste(shared, "is missing"))
    }
  }

  # The issues report what is missing.
  results$app_files <- list(exists = TRUE, type = "suite")
  results$suite <- list(apps = ids)
  if (verbose) {
    if (length(issues) == 0L) {
      cli::cli_alert_success("App files: a suite of {length(ids)} app{?s}, {.val {ids}}")
    }
    for (issue in issues) cli::cli_alert_danger("{issue}")
  }
  results$issues <- c(results$issues, issues)
  results
}

#' Check a suite's launcher icons
#'
#' The launcher loads each app's `icon` from `ui/`, relative to itself, so a
#' listed icon that is not there is an issue. An empty `icon` is none: the
#' launcher shows the app's initial.
#'
#' @inheritParams check_suite_app_files
#' @return `results`, with an issue for each missing icon.
#' @keywords internal
check_suite_icons <- function(results, project_dir, suite, verbose) {
  issues <- character(0)
  for (app in suite$apps) {
    icon <- app$icon
    if (!is.null(icon) && nzchar(icon) &&
        !fs::file_exists(fs::path(project_dir, "ui", icon))) {
      issues <- c(issues, sprintf('ui/%s is missing (app "%s")', icon, app$id))
    }
  }
  if (verbose) {
    for (issue in issues) cli::cli_alert_danger("{issue}")
  }
  results$issues <- c(results$issues, issues)
  results
}

#' Check the runtimes a suite's native apps need
#'
#' The runtime of each language that has a `bundled` native app, as
#' [check_bundled_runtime()] checks a single app's, and the runtime manifest
#' in the folder of each `auto-download` native app
#' ([check_runtime_manifest()]). A native app is an R app when its type
#' starts with `r-` and a Python app otherwise, as the wrapper picks its
#' backend.
#'
#' @param resources Character. The project's `resources` folder.
#' @param apps List. The apps from [read_suite_manifest()].
#' @param verbose Logical. Whether to print what it finds.
#' @return Character. One issue for each failure.
#' @keywords internal
check_suite_runtimes <- function(resources, apps, verbose) {
  native <- Filter(function(app) app$kind == "native", apps)
  strategies <- vapply(native, function(app) app$strategy, character(1))
  languages <- vapply(native, function(app) {
    if (startsWith(app$type, "r-")) "r" else "python"
  }, character(1))

  issues <- character(0)
  for (language in intersect(c("r", "python"), languages[strategies == "bundled"])) {
    found <- check_bundled_runtime(resources, language)
    if (verbose && !is.null(found$executable)) {
      cli::cli_alert_success("Bundled runtime: {.path {found$executable}}")
    }
    issues <- c(issues, found$issues)
  }
  for (i in which(strategies == "auto-download")) {
    found <- check_runtime_manifest(resources, languages[[i]], verbose,
                                    folder = native[[i]]$folder)
    issues <- c(issues, found$issues)
  }
  issues
}

# Whether `dir` is a folder that holds at least one file.
holds_files <- function(dir) {
  fs::dir_exists(dir) &&
    length(list.files(dir, recursive = TRUE, all.files = TRUE)) > 0
}

#' Read a JSON file of a generated Tauri project
#'
#' @param path Character. The file's path.
#' @return `list(exists, valid, content)`. `valid` is `FALSE` when the file
#'   is missing or does not parse, and `content` is then `NULL`.
#' @keywords internal
read_project_json <- function(path) {
  if (!unname(fs::file_exists(path))) {
    return(list(exists = FALSE, valid = FALSE, content = NULL))
  }
  content <- tryCatch(jsonlite::read_json(path), error = function(e) e)
  valid <- !inherits(content, "error")
  list(exists = TRUE, valid = valid, content = if (valid) content)
}

#' Print what a project's JSON file holds
#'
#' @param label Character. The file's path in the project.
#' @param json List from [read_project_json()].
#' @return `NULL`, invisibly.
#' @keywords internal
report_project_json <- function(label, json) {
  if (!json$exists) {
    cli::cli_alert_danger("{label}: Not found")
  } else if (!json$valid) {
    cli::cli_alert_danger("{label}: Invalid JSON")
  } else {
    cli::cli_alert_success("{label}: Found")
  }
  invisible(NULL)
}

#' A string field of a parsed JSON object
#'
#' @param json The parsed JSON, or `NULL`.
#' @param key Character. The field's name.
#' @return The field's value when it is one string, otherwise `NULL`.
#' @keywords internal
json_string <- function(json, key) {
  value <- if (is.list(json)) json[[key]]
  if (is.character(value) && length(value) == 1) value
}

#' The Tauri version a generated Cargo.toml asks for
#'
#' Reads the exact version from the `tauri = { version = "=..." }` line that
#' [write_cargo_toml()] writes.
#'
#' @param path Character. The path of `src-tauri/Cargo.toml`.
#' @return The version, such as `"2.13.0"`, or `NULL` when the file has no
#'   such line or cannot be read.
#' @keywords internal
cargo_toml_tauri_version <- function(path) {
  lines <- tryCatch(readLines(path, warn = FALSE), error = function(e) character(0))
  toml <- paste(lines, collapse = "\n")
  match <- regmatches(toml, regexec('tauri = \\{ version = "=([^"]+)"', toml))[[1]]
  if (length(match) == 2) match[[2]]
}

#' The bundles in a project's dist folder
#'
#' Lists the files in `dist/` and in its per-target folders. A macOS `.app`
#' is a folder: it is listed once, without the files inside it.
#'
#' @param dist Character. The path of `dist/`.
#' @return Character vector of paths relative to `dist/`; empty when the
#'   folder is missing or empty.
#' @keywords internal
dist_bundles <- function(dist) {
  entries <- list.files(dist, recursive = TRUE, include.dirs = TRUE)
  entries <- entries[!grepl("\\.app/", entries)]
  is_folder <- fs::is_dir(fs::path(dist, entries))
  entries[!is_folder | grepl("\\.app$", entries)]
}
