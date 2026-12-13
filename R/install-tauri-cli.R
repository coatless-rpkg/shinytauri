#' The download URL of a prebuilt Tauri CLI
#'
#' @param version Character string. The Tauri CLI version, such as `"2.13.0"`.
#' @param triple Character string. The Rust target triple of the host, such as
#'   `"aarch64-apple-darwin"`.
#' @return Character string. The `cargo-tauri-<triple>` asset of the
#'   `tauri-cli-v<version>` GitHub release: a `.zip` for macOS and Windows, a
#'   `.tgz` for Linux.
#' @keywords internal
tauri_cli_download_url <- function(version, triple) {
  ext <- if (grepl("apple|windows", triple)) "zip" else "tgz"
  paste0("https://github.com/tauri-apps/tauri/releases/download/tauri-cli-v", version,
         "/cargo-tauri-", triple, ".", ext)
}

#' Where shinytauri caches a Tauri CLI
#'
#' Builds the path from `cache_dir(create = FALSE)`, so it creates nothing.
#'
#' @param version Character string. The Tauri CLI version.
#' @param platform Character string. `"mac"`, `"win"` or `"linux"`.
#' @param arch Character string. `"x64"` or `"arm64"`.
#' @return The path `<cache>/tauri-cli/<platform>/<arch>/<version>`.
#' @keywords internal
tauri_cli_install_path <- function(version, platform = detect_current_platform(),
                                   arch = detect_current_arch()) {
  fs::path(cache_dir(create = FALSE), "tauri-cli", platform, arch, version)
}

#' Find the Tauri CLI in a directory
#'
#' A prebuilt archive puts `cargo-tauri` at the top; `cargo install --root`
#' puts it in `bin`.
#'
#' @param dir Character string. A directory.
#' @return The path of the first of `<dir>/cargo-tauri` and
#'   `<dir>/bin/cargo-tauri` (with `.exe` on Windows) that exists, or `NULL`.
#' @keywords internal
tauri_cli_in_dir <- function(dir) {
  exe <- exe_name("cargo-tauri")
  candidates <- fs::path(dir, c(exe, fs::path("bin", exe)))
  found <- candidates[fs::file_exists(candidates)]
  if (length(found) == 0) NULL else found[[1]]
}

#' Tauri CLIs in the shinytauri cache for this machine
#'
#' Only folders named like `2.13.0` count, so the `<version>.staging-<pid>`
#' folder of an install that was killed is never picked.
#'
#' @return Character vector. The cached versions for this machine's platform
#'   and architecture that contain a Tauri CLI, newest first.
#' @keywords internal
tauri_cli_list_installed <- function() {
  dir <- fs::path(cache_dir(create = FALSE), "tauri-cli", detect_current_platform(), detect_current_arch())
  if (!fs::dir_exists(dir)) return(character(0))
  versions <- basename(fs::dir_ls(dir))
  versions <- versions[grepl("^[0-9]+\\.[0-9]+\\.[0-9]+$", versions)]
  has_cli <- vapply(versions, function(v) !is.null(tauri_cli_in_dir(fs::path(dir, v))),
                    logical(1), USE.NAMES = FALSE)
  versions <- versions[has_cli]
  versions[order(numeric_version(versions), decreasing = TRUE)]
}

#' Find a Tauri CLI
#'
#' @param version Character string or `NULL`. A Tauri CLI version to look for
#'   in the cache only.
#' @return The path to `cargo-tauri`, or `NULL`. With `version`, the cached CLI
#'   of that version. Otherwise the first of: the cached CLI shinytauri pins,
#'   the newest cached CLI of the Tauri major version shinytauri uses, and
#'   `cargo-tauri` on `PATH`.
#' @keywords internal
tauri_cli_executable <- function(version = NULL) {
  if (!is.null(version)) return(tauri_cli_in_dir(tauri_cli_install_path(version)))

  pinned <- tauri_cli_in_dir(tauri_cli_install_path(SHINYTAURI_DEFAULTS$tauri_toolchain$cli))
  if (!is.null(pinned)) return(pinned)

  cached <- tauri_cli_list_installed()
  cached <- cached[is_tauri_major(cached)]
  if (length(cached) > 0) return(tauri_cli_in_dir(tauri_cli_install_path(cached[[1]])))

  on_path <- Sys.which("cargo-tauri")
  if (nzchar(on_path)) unname(on_path) else NULL
}

#' Whether versions belong to the Tauri major version shinytauri uses
#'
#' @param version Character vector of versions such as `"2.13.0"`, or `NULL`.
#' @return Logical vector, `TRUE` where the major version is `TAURI_MAJOR`;
#'   `FALSE` for `NULL`.
#' @keywords internal
is_tauri_major <- function(version) {
  if (is.null(version)) return(FALSE)
  sub("\\..*$", "", version) == as.character(TAURI_MAJOR)
}

#' The version a Tauri CLI reports
#'
#' @param path Character string. Path to `cargo-tauri`.
#' @return Character string such as `"2.13.0"`, from `cargo-tauri --version`,
#'   or `NULL` when it exits with a non-zero status or cannot start.
#' @keywords internal
tauri_cli_version <- function(path) {
  result <- run_command_safe(path, "--version")
  if (!isTRUE(result$status == 0)) return(NULL)
  parse_semver(result$stdout)
}

#' The SHA-256 that GitHub publishes for a Tauri CLI release asset
#'
#' @param version Character string. The Tauri CLI version.
#' @param asset Character string. The asset's file name, such as
#'   `"cargo-tauri-aarch64-apple-darwin.zip"`.
#' @return Character string. The hex digest of `asset` in the
#'   `tauri-cli-v<version>` release, without its `sha256:` prefix. `NULL` when
#'   the release or asset has no digest, or the request fails.
#' @keywords internal
tauri_cli_published_sha256 <- function(version, asset) {
  url <- paste0("https://api.github.com/repos/tauri-apps/tauri/releases/tags/tauri-cli-v", version)
  tryCatch({
    # A 404 or an offline host warns before it errors; the error gives NULL.
    assets <- suppressWarnings(jsonlite::fromJSON(url))$assets
    digest <- assets$digest[match(asset, assets$name)]
    if (length(digest) != 1 || is.na(digest) || !grepl("^sha256:[0-9a-fA-F]{64}$", digest)) {
      return(NULL)
    }
    sub("^sha256:", "", digest)
  }, error = function(e) NULL)
}

#' The SHA-256 a prebuilt Tauri CLI archive must have
#'
#' @param version Character string. The Tauri CLI version.
#' @param triple Character string. The Rust target triple of the host.
#' @return Character string. For the Tauri CLI shinytauri pins, the hash pinned
#'   for `triple`, with no request; for another version, the digest GitHub
#'   publishes, from [tauri_cli_published_sha256()]. `NULL` when there is none.
#' @keywords internal
tauri_cli_expected_sha256 <- function(version, triple) {
  pins <- SHINYTAURI_DEFAULTS$tauri_toolchain
  if (identical(version, pins$cli)) {
    return(if (triple %in% names(pins$cli_sha256)) pins$cli_sha256[[triple]])
  }
  tauri_cli_published_sha256(version, basename(tauri_cli_download_url(version, triple)))
}

#' Move a checked Tauri CLI into the cache
#'
#' Checks the CLI in `staging` first, and only then replaces `install_path`,
#' so a reinstall that fails leaves the working CLI in place.
#'
#' @param staging Character string. A directory holding the new CLI, at the
#'   top or in `bin`.
#' @param version Character string. The version the CLI must report.
#' @param install_path Character string. Where the CLI goes; see
#'   [tauri_cli_install_path()].
#' @return The path to `cargo-tauri` inside `install_path`. Aborts with class
#'   `shinytauri_tauri_cli_broken` when `staging` has no `cargo-tauri`, or it
#'   does not report `version`, and with class `shinytauri_tauri_cli_in_use`
#'   when the CLI already in `install_path` cannot be removed.
#' @keywords internal
install_staged_tauri_cli <- function(staging, version, install_path) {
  exe <- tauri_cli_in_dir(staging)
  if (is.null(exe)) {
    exe <- exe_name("cargo-tauri")
    cli::cli_abort(c(
      "No {.file {exe}} was found in the Tauri CLI {version} files",
      "i" = "Run {.code shinytauri::install_tauri_cli(\"{version}\", force = TRUE)} again, or add {.code method = \"cargo\"} to build it from source"
    ), class = "shinytauri_tauri_cli_broken")
  }

  # utils::unzip() drops the executable bit.
  if (.Platform$OS.type != "windows") Sys.chmod(exe, "755")

  if (!identical(tauri_cli_version(exe), version)) {
    cli::cli_abort(c(
      "The Tauri CLI {version} does not run on this machine",
      "i" = "On Linux the prebuilt CLI may need a newer glibc than this system has; {.code install_tauri_cli(version = \"{version}\", method = \"cargo\")} builds it from source"
    ), class = "shinytauri_tauri_cli_broken")
  }

  # unlink() reports a file it cannot remove, such as a cargo-tauri.exe that
  # is running on Windows, only through its return value.
  if (fs::dir_exists(install_path)) unlink(install_path, recursive = TRUE)
  if (fs::dir_exists(install_path)) {
    cli::cli_abort(c(
      "Could not remove the Tauri CLI already in {.path {install_path}}",
      "i" = "Close any program that is running {.file cargo-tauri}, then run {.code shinytauri::install_tauri_cli(\"{version}\", force = TRUE)} again"
    ), class = "shinytauri_tauri_cli_in_use")
  }
  fs::dir_create(fs::path_dir(install_path), recurse = TRUE)
  fs::file_move(staging, install_path)
  tauri_cli_in_dir(install_path)
}

#' Download a prebuilt Tauri CLI and check it
#'
#' Looks up the expected SHA-256 first, and downloads nothing without one. The
#' archive is checked, then extracted into `<install_path>.staging-<pid>`, which
#' is removed on exit, and handed to [install_staged_tauri_cli()].
#'
#' @param version Character string. The Tauri CLI version.
#' @param triple Character string. The Rust target triple of the host.
#' @param install_path Character string. Where the CLI goes; see
#'   [tauri_cli_install_path()].
#' @param verbose Logical. Whether to show progress messages.
#' @return The path to `cargo-tauri` inside `install_path`. Aborts with class
#'   `shinytauri_checksum_unavailable`, `shinytauri_download_failed`,
#'   `shinytauri_checksum_mismatch`, `shinytauri_tauri_cli_broken` (also when
#'   extracting the archive warns) or `shinytauri_tauri_cli_in_use`.
#' @keywords internal
download_tauri_cli_binary <- function(version, triple, install_path, verbose = TRUE) {
  url <- tauri_cli_download_url(version, triple)
  asset <- basename(url)
  expected <- tauri_cli_expected_sha256(version, triple)
  if (is.null(expected)) {
    cli::cli_abort(c(
      "No SHA-256 is published for {.file {asset}}",
      "i" = "shinytauri installs a prebuilt Tauri CLI only after checking it. {.code install_tauri_cli(version = \"{version}\", method = \"cargo\")} builds it from source instead."
    ), class = "shinytauri_checksum_unavailable")
  }

  ext <- tools::file_ext(url)
  archive <- tempfile("cargo-tauri-", fileext = paste0(".", ext))
  on.exit(unlink(archive), add = TRUE)
  if (verbose) cli::cli_alert_info("Downloading {.url {url}}")
  failure <- tryCatch({
    status <- utils::download.file(url, archive, mode = "wb", quiet = !verbose)
    if (status != 0) paste("download.file() returned status", status)
  }, error = function(e) conditionMessage(e))
  if (!is.null(failure)) {
    cli::cli_abort(c(
      "Could not download the Tauri CLI {version}",
      "x" = "{.url {url}}: {failure}",
      "i" = "Check your connection to github.com, then run {.code shinytauri::install_tauri_cli(\"{version}\")} again"
    ), class = "shinytauri_download_failed")
  }

  # compute_sha256() gives NA for a missing file and NULL when hashing fails:
  # either way the download is unchecked, so it is refused.
  actual <- compute_sha256(archive)
  if (is.null(actual) || is.na(actual) || !identical(tolower(actual), tolower(expected))) {
    actual <- if (is.null(actual) || is.na(actual)) "unavailable" else actual
    cli::cli_abort(c(
      "The downloaded {.file {asset}} does not match its SHA-256 checksum",
      "x" = "Expected: {expected}",
      "x" = "Actual: {actual}",
      "i" = "The download may be corrupted or tampered with. Run {.code shinytauri::install_tauri_cli(\"{version}\")} again."
    ), class = "shinytauri_checksum_mismatch")
  }
  if (verbose) cli::cli_alert_success("Verified the SHA-256 checksum")

  staging <- paste0(install_path, ".staging-", Sys.getpid())
  unlink(staging, recursive = TRUE)
  fs::dir_create(staging, recurse = TRUE)
  on.exit(unlink(staging, recursive = TRUE), add = TRUE)
  if (verbose) cli::cli_alert_info("Extracting {.file {asset}}")
  # A damaged archive, or a tar that fails, may only warn and leave part of the
  # files. The handlers only return the text: tryCatch() nests them, so an
  # abort from the warning handler would be caught by the error handler.
  failure <- tryCatch({
    if (identical(ext, "zip")) {
      utils::unzip(archive, exdir = staging)
    } else {
      utils::untar(archive, exdir = staging, tar = extract_tar_program())
    }
    NULL
  }, warning = function(w) conditionMessage(w), error = function(e) conditionMessage(e))
  if (!is.null(failure)) {
    cli::cli_abort(c(
      "Could not extract the Tauri CLI {version} from {.file {asset}}",
      "x" = "{failure}",
      "i" = "{.code install_tauri_cli(version = \"{version}\", method = \"cargo\")} builds it from source instead"
    ), class = "shinytauri_tauri_cli_broken")
  }

  install_staged_tauri_cli(staging, version, install_path)
}

#' Build a Tauri CLI from source with cargo
#'
#' Runs `cargo install tauri-cli --version =<version> --locked` from the Rust
#' toolchain that [rust_toolchain()] chooses, in its environment, into
#' `<install_path>.staging-<pid>`, which is removed on exit, and hands the
#' result to [install_staged_tauri_cli()].
#'
#' @param version Character string. The Tauri CLI version.
#' @param install_path Character string. Where the CLI goes; see
#'   [tauri_cli_install_path()].
#' @param verbose Logical. Whether to show progress messages and cargo's
#'   output.
#' @return The path to `cargo-tauri` inside `install_path`. Aborts with class
#'   `shinytauri_rust_not_found` without Rust, `shinytauri_tauri_cli_build_failed`
#'   when cargo fails, `shinytauri_tauri_cli_broken` or
#'   `shinytauri_tauri_cli_in_use`.
#' @keywords internal
build_tauri_cli_with_cargo <- function(version, install_path, verbose = TRUE) {
  rust <- rust_toolchain()
  cargo <- rust_executable("cargo", rust)
  if (is.null(cargo)) {
    cli::cli_abort(c(
      "Building the Tauri CLI from source needs Rust, which was not found",
      "i" = "Install it with: {.code shinytauri::install_rust()}"
    ), class = "shinytauri_rust_not_found")
  }

  if (verbose) {
    cli::cli_alert_info("Building the Tauri CLI {version} from source with cargo. This compiles about 525 crates and takes several minutes.")
  }
  staging <- paste0(install_path, ".staging-", Sys.getpid())
  unlink(staging, recursive = TRUE)
  fs::dir_create(staging, recurse = TRUE)
  on.exit(unlink(staging, recursive = TRUE), add = TRUE)

  result <- run_toolchain_install(
    cargo,
    c("install", "tauri-cli", "--version", paste0("=", version), "--locked", "--root", staging),
    env = rust_subprocess_env(rust),
    verbose = verbose
  )
  if (result$status != 0) {
    cli::cli_abort(c(
      "cargo could not build the Tauri CLI {version}",
      local_r_output_bullets(result$stderr, "Last lines of cargo's output:", n = 20),
      "i" = "Fix what cargo reports, then run {.code shinytauri::install_tauri_cli(\"{version}\", method = \"cargo\")} again"
    ), class = "shinytauri_tauri_cli_build_failed")
  }

  install_staged_tauri_cli(staging, version, install_path)
}

#' Install the Tauri CLI
#'
#' Installs `cargo-tauri`, the command-line tool that builds Tauri apps, into
#' the shinytauri cache: the version shinytauri pins, or another Tauri 2
#' version. It needs no admin rights, and it does not change `PATH`.
#'
#' @details
#' A prebuilt CLI is installed only after its archive matches its SHA-256
#' checksum: for the pinned version the checksum ships with shinytauri, and for
#' another version it is the digest GitHub publishes for the release asset.
#' The new CLI must run and report its version before it replaces one already
#' in the cache, so a failed reinstall leaves the old CLI working.
#'
#' @param version Character string or `NULL`. The Tauri CLI to install: `NULL`
#'   for the version shinytauri pins, 2.13.0, or another Tauri 2 version such
#'   as `"2.12.6"`.
#' @param method Character string. How to install it:
#'   * `"auto"` (default): download the prebuilt CLI, and build it with cargo
#'     instead when the prebuilt one cannot be downloaded, has no published
#'     checksum, or does not run on this machine. A download whose checksum
#'     does not match stops the install.
#'   * `"binary"`: only download the prebuilt CLI.
#'   * `"cargo"`: only build it from source with `cargo install`, which needs
#'     Rust (see [install_rust()]) and takes several minutes.
#' @param force Logical. Whether to install again even when that version is
#'   already cached. Default is `FALSE`.
#' @param verbose Logical. Whether to print progress messages. Default is
#'   `TRUE`.
#'
#' @return Invisibly, the path to the installed `cargo-tauri`.
#'
#' @seealso [install_rust()]
#'
#' @examplesIf interactive()
#' # Install the pinned Tauri CLI
#' install_tauri_cli()
#'
#' # Build it from source with cargo instead
#' install_tauri_cli(method = "cargo")
#'
#' @export
install_tauri_cli <- function(version = NULL, method = c("auto", "binary", "cargo"),
                              force = FALSE, verbose = TRUE) {
  method <- match.arg(method)
  pin <- SHINYTAURI_DEFAULTS$tauri_toolchain$cli
  version <- version %||% pin
  if (!is.character(version) || length(version) != 1 || is.na(version) ||
      !grepl("^[0-9]+\\.[0-9]+\\.[0-9]+$", version) || !is_tauri_major(version)) {
    cli::cli_abort(c(
      "shinytauri uses the Tauri {TAURI_MAJOR} CLI, not {version}",
      "i" = "Use a Tauri {TAURI_MAJOR} version such as {.code version = \"{pin}\"}, or {.code version = NULL} for the pinned CLI"
    ), class = "shinytauri_tauri_major_unsupported")
  }

  existing <- tauri_cli_executable(version)
  if (!is.null(existing) && !force) {
    if (verbose) {
      cli::cli_alert_info("Tauri CLI {version} already installed at {.path {existing}}")
      cli::cli_alert_info("Use {.code force = TRUE} to reinstall")
    }
    return(invisible(existing))
  }

  if (verbose) cli::cli_h1("Installing the Tauri CLI {version}")
  install_path <- tauri_cli_install_path(version)
  binary <- function() download_tauri_cli_binary(version, rust_target_triple(), install_path, verbose = verbose)
  cargo <- function() build_tauri_cli_with_cargo(version, install_path, verbose = verbose)
  fall_back <- function(e) {
    if (verbose) cli::cli_alert_warning("The prebuilt Tauri CLI is not usable here ({conditionMessage(e)}); building it with cargo")
    cargo()
  }
  exe <- switch(method,
    binary = binary(),
    cargo = cargo(),
    auto = tryCatch(binary(),
                    shinytauri_download_failed = fall_back,
                    shinytauri_tauri_cli_broken = fall_back,
                    shinytauri_checksum_unavailable = fall_back)
  )

  if (verbose) {
    cli::cli_alert_success("Tauri CLI {version} installed successfully")
    cli::cli_alert_info("Location: {.path {exe}}")
  }
  invisible(exe)
}

#' Find the pinned Tauri CLI, or install it
#'
#' Builds always use the Tauri CLI shinytauri pins, never another cached CLI
#' or one on `PATH`. A pinned CLI that does not run, or that reports another
#' version, is installed again.
#'
#' @param verbose Logical. Whether to print progress messages.
#' @return The path to the pinned `cargo-tauri`: the cached one when it
#'   reports the pinned version, or else the one [install_tauri_cli()]
#'   installs.
#' @keywords internal
ensure_tauri_cli <- function(verbose = TRUE) {
  pin <- SHINYTAURI_DEFAULTS$tauri_toolchain$cli
  exe <- tauri_cli_executable(pin)
  if (!is.null(exe) && identical(tauri_cli_version(exe), pin)) return(exe)
  # Without force, install_tauri_cli() would return the same CLI.
  install_tauri_cli(version = pin, force = !is.null(exe), verbose = verbose)
}
