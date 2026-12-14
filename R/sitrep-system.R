#' System Requirements Situation Report
#'
#' Checks system requirements for shinytauri: the operating system and
#' architecture, R, the Rust toolchain and the Tauri CLI, Python, container
#' engines and the cache. It asks each of Docker and Podman that it finds
#' whether its engine runs, waiting at most 10 seconds for each. A missing
#' or stopped engine is not an issue: only the container strategy needs one.
#'
#' @param verbose Logical. Whether to print detailed output. Default is TRUE.
#'
#' @return Invisibly returns a list with diagnostic information. Among it,
#'   `container_engine` is the first of Docker and Podman found, and
#'   `container_engines` lists each one found as a list of `engine`, `path`,
#'   `state` (`"running"` or `"not running"`) and `version` (Docker's server
#'   version, or `NULL`).
#'
#' @examplesIf interactive()
#' # Starts Rust, Python, Docker and Podman to ask for their versions
#' sitrep_tauri_system()
#'
#' # Get diagnostic info without printing
#' info <- sitrep_tauri_system(verbose = FALSE)
#'
#' @export
sitrep_tauri_system <- function(verbose = TRUE) {
  if (verbose) {
    cli::cli_h1("System Requirements Report")
  }

  results <- new_sitrep_results(list(
    platform = NULL,
    arch = NULL,
    rust = list(installed = FALSE, version = NULL, cargo_version = NULL,
                source = NULL, toolchain = NULL, targets = character(0)),
    tauri_cli = list(installed = FALSE, version = NULL, path = NULL),
    r_version = as.character(getRversion())
  ))

  # Check platform and architecture
  detect_error <- tryCatch({
    results$platform <- detect_current_platform()
    results$arch <- detect_current_arch()

    if (verbose) {
      cli::cli_alert_success("Platform: {results$platform}")
      cli::cli_alert_success("Architecture: {results$arch}")
    }
    NULL
  }, error = identity)
  if (!is.null(detect_error)) {
    results$issues <- c(results$issues, "Could not detect platform/architecture")
    if (verbose) {
      cli::cli_alert_danger("Could not detect platform/architecture")
    }
  }

  # Check R version (matches DESCRIPTION Depends: R (>= 4.5.0))
  r_version_num <- numeric_version(results$r_version)
  if (r_version_num >= "4.5.0") {
    if (verbose) {
      cli::cli_alert_success("R: v{results$r_version}")
    }
  } else {
    results$issues <- c(results$issues, "R version too old")
    results$recommendations <- c(results$recommendations, "Update R to version 4.5.0 or higher")
    if (verbose) {
      cli::cli_alert_warning("R: v{results$r_version} (version 4.5.0+ required)")
    }
  }

  # Rust and the Tauri CLI
  if (verbose) cli::cli_h2("Rust and Tauri CLI")

  rust <- rust_toolchain()
  probe <- if (!is.null(rust$bin_dir)) rust_toolchain_probe(rust)
  rust_version <- probe$rustc
  results$rust <- list(
    installed = !is.null(rust_version),
    version = rust_version,
    cargo_version = probe$cargo,
    source = rust$source,
    toolchain = rust$toolchain,
    targets = probe$targets %||% character(0)
  )

  if (is.null(rust_version)) {
    results$issues <- c(results$issues, "Rust not found")
    results$recommendations <- c(results$recommendations,
      "Install with: shinytauri::install_rust() or from https://rustup.rs/")
    if (verbose) {
      cli::cli_alert_danger("Rust: Not found")
    }
  } else if (isTRUE(numeric_version(rust_version, strict = FALSE) < RUST_MIN_VERSION)) {
    results$issues <- c(results$issues, "Rust version too old")
    results$recommendations <- c(results$recommendations,
      paste0("Update Rust to ", RUST_MIN_VERSION, " or newer with: shinytauri::install_rust()"))
    if (verbose) {
      cli::cli_alert_warning("Rust: {rust_version} ({RUST_MIN_VERSION} or newer required)")
    }
  } else if (verbose) {
    cargo <- if (is.null(probe$cargo)) "cargo version unknown" else paste("cargo", probe$cargo)
    source_label <- switch(rust$source,
                           managed = "installed by shinytauri",
                           rustup = "rustup",
                           path = "on PATH")
    targets <- if (length(probe$targets) > 0) paste(probe$targets, collapse = ", ") else "none"
    cli::cli_alert_success("Rust: {rust_version} ({cargo}, {source_label})")
    cli::cli_alert_info("Rust targets: {targets}")
  }

  tauri_cli <- tauri_cli_executable()
  if (is.null(tauri_cli)) {
    results$recommendations <- c(results$recommendations,
      "Install the Tauri CLI with: shinytauri::install_tauri_cli(), or let export() install it")
    if (verbose) {
      cli::cli_alert_info("Tauri CLI: not installed (export() installs it)")
    }
  } else {
    tauri_cli <- as.character(tauri_cli)
    tauri_cli_ver <- tauri_cli_version(tauri_cli)
    results$tauri_cli <- list(installed = TRUE, version = tauri_cli_ver, path = tauri_cli)

    if (is.null(tauri_cli_ver)) {
      results$issues <- c(results$issues, "Tauri CLI did not report its version")
      results$recommendations <- c(results$recommendations,
        "Reinstall the Tauri CLI with: shinytauri::install_tauri_cli(force = TRUE)")
      if (verbose) {
        cli::cli_alert_warning("Tauri CLI: {.path {tauri_cli}} did not report its version")
      }
    } else if (!is_tauri_major(tauri_cli_ver)) {
      results$issues <- c(results$issues, paste0("Tauri CLI is not version ", TAURI_MAJOR))
      results$recommendations <- c(results$recommendations,
        paste0("Install the Tauri ", TAURI_MAJOR, " CLI with: shinytauri::install_tauri_cli()"))
      if (verbose) {
        cli::cli_alert_warning("Tauri CLI: {tauri_cli_ver} (version {TAURI_MAJOR} required)")
      }
    } else if (verbose) {
      cli::cli_alert_success("Tauri CLI: {tauri_cli_ver} ({.path {tauri_cli}})")
    }
  }

  # Python availability
  if (verbose) cli::cli_h2("Python")

  python_cmd <- find_python_command()
  if (!is.null(python_cmd)) {
    py_result <- run_command_safe(python_cmd, c("--version"), timeout = 10)
    if (py_result$status == 0) {
      py_version <- trimws(paste0(py_result$stdout, py_result$stderr))
      if (verbose) cli::cli_alert_success("{py_version}")
      results$python_version <- py_version

      # Check Python packages needed for py-shiny with shinylive or native strategies
      check_py_pkg <- function(label, validator_fn, install_cmd) {
        chk <- tryCatch(
          list(ok = TRUE, version = validator_fn()),
          error = function(e) list(ok = FALSE)
        )
        if (isTRUE(chk$ok)) {
          if (verbose) cli::cli_alert_success("Python {label}: {chk$version} (ready)")
        } else {
          if (verbose) {
            cli::cli_alert_info("Python {label}: not usable")
            cli::cli_alert_info("  Install with: {.code {install_cmd}}")
          }
        }
        chk$version  # NULL when !ok
      }

      results$python_shinylive_version <- check_py_pkg(
        "shinylive", validate_python_shinylive_installed, "pip install shinylive"
      )
      results$python_shiny_version <- check_py_pkg(
        "shiny", validate_python_shiny_installed, "pip install shiny"
      )
    } else {
      if (verbose) cli::cli_alert_warning("Python found but failed to run")
      results$issues <- c(results$issues, "Python found but not working")
    }
  } else {
    if (verbose) cli::cli_alert_info("Python: not found (needed for py-shiny apps)")
    results$python_available <- FALSE
  }

  # Container engines: each one found, and whether it runs. The system report
  # has no project, so an engine that is missing or stopped is no issue.
  if (verbose) cli::cli_h2("Container Engine")

  results$container_engine <- detect_container_engine()
  results$container_engines <- container_engine_states()
  if (verbose) {
    if (length(results$container_engines) == 0) {
      cli::cli_alert_info("Docker/Podman: not found (needed for container strategy)")
    }
    for (engine in results$container_engines) {
      if (!identical(engine$state, "running")) {
        cli::cli_alert_info("{engine$engine}: installed, not running")
      } else if (is.null(engine$version)) {
        cli::cli_alert_success("{engine$engine}: running")
      } else {
        cli::cli_alert_success("{engine$engine}: running (server {engine$version})")
      }
      if (identical(engine$engine, "docker") && identical(results$platform, "linux") &&
          !is.null(engine$version) && older_than_28(engine$version)) {
        cli::cli_alert_warning(
          "Docker {engine$version} lets other machines on the local network reach published ports; update to 28 or newer."
        )
      }
    }
  }

  # Cached runtimes
  if (verbose) cli::cli_h2("Cached Runtimes")

  has_cached <- FALSE
  r_cache_base <- fs::path(cache_dir(create = FALSE), "r")
  if (fs::dir_exists(r_cache_base)) {
    r_dirs <- fs::dir_ls(r_cache_base, recurse = TRUE, type = "directory")
    r_version_dirs <- r_dirs[grepl("\\d+\\.\\d+\\.\\d+$", r_dirs)]
    if (length(r_version_dirs) > 0) {
      r_versions <- basename(r_version_dirs)
      if (verbose) cli::cli_alert_success("Cached R runtimes: {paste(r_versions, collapse = ', ')}")
      results$cached_r_versions <- r_versions
      has_cached <- TRUE
    }
  }

  py_cache_base <- fs::path(cache_dir(create = FALSE), "python")
  if (fs::dir_exists(py_cache_base)) {
    py_dirs <- fs::dir_ls(py_cache_base, recurse = TRUE, type = "directory")
    py_version_dirs <- py_dirs[grepl("\\d+\\.\\d+\\.\\d+$", py_dirs)]
    if (length(py_version_dirs) > 0) {
      py_versions <- basename(py_version_dirs)
      if (verbose) cli::cli_alert_success("Cached Python runtimes: {paste(py_versions, collapse = ', ')}")
      results$cached_python_versions <- py_versions
      has_cached <- TRUE
    }
  }

  rust_toolchains <- rust_managed_toolchains()
  if (length(rust_toolchains) > 0) {
    if (verbose) cli::cli_alert_success("Cached Rust toolchains: {paste(rust_toolchains, collapse = ', ')}")
    results$cached_rust_toolchains <- rust_toolchains
    has_cached <- TRUE
  }

  tauri_cli_versions <- tauri_cli_list_installed()
  if (length(tauri_cli_versions) > 0) {
    if (verbose) cli::cli_alert_success("Cached Tauri CLI: {paste(tauri_cli_versions, collapse = ', ')}")
    results$cached_tauri_cli_versions <- tauri_cli_versions
    has_cached <- TRUE
  }

  if (!has_cached && verbose) {
    cli::cli_alert_info("No cached runtimes found")
  }

  # Summary
  if (verbose) {
    if (length(results$issues) == 0) {
      cli::cli_alert_success("All system requirements satisfied")
    } else {
      cli::cli_alert_warning("Found {length(results$issues)} issue{?s}")

      if (length(results$recommendations) > 0) {
        cli::cli_h2("Recommendations")
        for (rec in results$recommendations) {
          cli::cli_alert_info("{rec}")
        }
      }
    }
  }

  invisible(results)
}

#' Ask each container engine whether it runs
#'
#' For each of Docker and Podman that [Sys.which()] finds, runs
#' `docker version --format {{.Server.Version}}` or `podman info`, waiting at
#' most 10 seconds. An engine whose command exits 0 is `"running"`, and
#' Docker's output is its server's version. A command that exits otherwise,
#' passes its limit or cannot be run leaves the engine `"not running"`.
#'
#' @return A list with one entry per engine found, each a list of `engine`
#'   (`"docker"` or `"podman"`), `path`, `state` (`"running"` or
#'   `"not running"`) and `version` (Docker's server version, or `NULL`).
#' @keywords internal
container_engine_states <- function() {
  states <- list()
  for (engine in c("docker", "podman")) {
    path <- unname(Sys.which(engine))
    if (!nzchar(path)) next
    args <- if (engine == "docker") c("version", "--format", "{{.Server.Version}}") else "info"
    out <- tryCatch(
      processx::run(path, args, error_on_status = FALSE, timeout = 10),
      error = function(e) NULL
    )
    running <- isTRUE(out$status == 0L)
    version <- if (running && engine == "docker") trimws(out$stdout)
    if (!is.null(version) && !nzchar(version)) version <- NULL
    states[[length(states) + 1L]] <- list(
      engine = engine,
      path = path,
      state = if (running) "running" else "not running",
      version = version
    )
  }
  states
}

#' Whether a Docker version reads below 28
#'
#' The wrapper's rule: one leading `v` is dropped, and the digits before the
#' first other character are the major version. A version whose major
#' version cannot be read is not below 28.
#'
#' @param version Character. A Docker server version, such as `"27.5.1"`.
#' @return `TRUE` when the major version reads below 28.
#' @keywords internal
older_than_28 <- function(version) {
  version <- sub("^v", "", version)
  major <- regmatches(version, regexpr("^[0-9]+", version))
  length(major) == 1L && as.numeric(major) < 28
}
