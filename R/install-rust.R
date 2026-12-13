#' Run a process that installs part of the Rust toolchain
#'
#' Every process that [install_rust()] starts goes through here. It runs with
#' no time limit, since a toolchain download can take minutes.
#'
#' @param command Character string. The program to run.
#' @param args Character vector. Its arguments.
#' @param env Named character vector or `NULL`. The `env` argument of
#'   [processx::run()]; `NULL` runs in the current environment.
#' @param verbose Logical. Whether to show the process's output as it runs.
#' @return `list(status, stdout, stderr)`. Never throws: a process that cannot
#'   start gives status `1` with the error message as `stderr`.
#' @keywords internal
run_toolchain_install <- function(command, args, env = NULL, verbose = TRUE) {
  tryCatch({
    result <- processx::run(command, args, env = env %||% "current", echo = verbose,
                            error_on_status = FALSE, timeout = Inf)
    list(status = result$status, stdout = result$stdout, stderr = result$stderr)
  }, error = function(e) list(status = 1L, stdout = "", stderr = conditionMessage(e)))
}

#' The download URL of a pinned rustup-init
#'
#' @param host Character string. The Rust target triple of this machine, such
#'   as `"aarch64-apple-darwin"`.
#' @param rustup_version Character string. The rustup release.
#' @return Character string.
#'   `https://static.rust-lang.org/rustup/archive/<rustup_version>/<host>/rustup-init`,
#'   with `.exe` for a Windows host.
#' @keywords internal
rustup_init_url <- function(host, rustup_version = SHINYTAURI_DEFAULTS$tauri_toolchain$rustup) {
  file <- if (endsWith(host, "-windows-msvc")) "rustup-init.exe" else "rustup-init"
  paste0("https://static.rust-lang.org/rustup/archive/", rustup_version, "/", host, "/", file)
}

#' Download rustup-init and check it against its published checksum
#'
#' Fetches the SHA-256 published beside rustup-init first, and downloads
#' nothing when that fails. A download whose hash differs, or cannot be
#' computed, is deleted.
#'
#' @param host Character string. The Rust target triple of this machine.
#' @param dest_dir Character string. An existing directory to download into.
#' @param verbose Logical. Whether to show progress messages.
#' @return The path to `<dest_dir>/rustup-init` (`rustup-init.exe` on
#'   Windows), executable except on Windows. Aborts with class
#'   `shinytauri_checksum_unavailable`, `shinytauri_download_failed` or
#'   `shinytauri_checksum_mismatch`.
#' @keywords internal
download_rustup_init <- function(host, dest_dir, verbose = TRUE) {
  url <- rustup_init_url(host)
  expected <- fetch_published_sha256(paste0(url, ".sha256"))
  if (is.null(expected)) {
    cli::cli_abort(c(
      "Could not fetch the SHA-256 checksum published for rustup-init",
      "i" = "shinytauri runs rustup-init only after checking it. Check your connection to static.rust-lang.org and try again."
    ), class = "shinytauri_checksum_unavailable")
  }

  path <- fs::path(dest_dir, basename(url))
  if (verbose) cli::cli_alert_info("Downloading {.url {url}}")
  failure <- tryCatch({
    status <- utils::download.file(url, path, mode = "wb", quiet = !verbose)
    if (status != 0) paste("download.file() returned status", status)
  }, error = function(e) conditionMessage(e))
  if (!is.null(failure)) {
    unlink(path)
    cli::cli_abort(c(
      "Could not download rustup-init",
      "x" = "{.url {url}}: {failure}",
      "i" = "Check your connection to static.rust-lang.org, then run {.code shinytauri::install_rust()} again"
    ), class = "shinytauri_download_failed")
  }

  # compute_sha256() gives NA for a missing file and NULL when hashing fails:
  # either way the download is unchecked, so it is refused.
  actual <- compute_sha256(path)
  if (is.null(actual) || is.na(actual) || !identical(tolower(actual), tolower(expected))) {
    unlink(path)
    actual <- if (is.null(actual) || is.na(actual)) "unavailable" else actual
    cli::cli_abort(c(
      "The downloaded rustup-init does not match the SHA-256 checksum published for it",
      "x" = "Expected: {expected}",
      "x" = "Actual: {actual}",
      "i" = "The download may be corrupted or tampered with. Run {.code shinytauri::install_rust()} again."
    ), class = "shinytauri_checksum_mismatch")
  }
  if (verbose) cli::cli_alert_success("Verified the SHA-256 checksum")

  if (.Platform$OS.type != "windows") Sys.chmod(path, "755")
  path
}

#' Install a toolchain and its targets with a rustup
#'
#' `rustup toolchain install` runs with `--no-self-update`, so it never
#' replaces `rustup` itself: the cached rustup stays the release whose
#' checksum [download_rustup_init()] checked, and a system rustup stays the
#' release its owner installed.
#'
#' @param rustup Character string. Path to `rustup`.
#' @param version Character string. The toolchain, such as `"1.100.1"`.
#' @param targets Character vector. Target triples to add; may be empty.
#' @param env Named character vector or `NULL`. The environment to run
#'   `rustup` in; see [run_toolchain_install()].
#' @param verbose Logical. Whether to show rustup's output as it runs.
#' @return `NULL`, invisibly. Aborts with class
#'   `shinytauri_rust_install_failed` when `rustup` exits with a non-zero
#'   status.
#' @keywords internal
rustup_install_toolchain <- function(rustup, version, targets, env = NULL, verbose = TRUE) {
  result <- run_toolchain_install(rustup,
                                  c("toolchain", "install", version, "--profile", "minimal",
                                    "--no-self-update"),
                                  env = env, verbose = verbose)
  if (result$status != 0) {
    cli::cli_abort(c(
      "rustup could not install Rust {version}",
      local_r_output_bullets(result$stderr, "Last lines of rustup's output:", n = 20),
      "i" = "Fix what rustup reports, then run {.code shinytauri::install_rust()} again"
    ), class = "shinytauri_rust_install_failed")
  }

  if (length(targets) > 0) {
    result <- run_toolchain_install(rustup, c("target", "add", "--toolchain", version, targets),
                                    env = env, verbose = verbose)
    if (result$status != 0) {
      cli::cli_abort(c(
        "rustup could not add the {.val {targets}} target{?s} to Rust {version}",
        local_r_output_bullets(result$stderr, "Last lines of rustup's output:", n = 20),
        "i" = "Fix what rustup reports, then run {.code shinytauri::install_rust()} again"
      ), class = "shinytauri_rust_install_failed")
    }
  }
  invisible(NULL)
}

#' Install the Rust toolchain
#'
#' Installs a Rust toolchain for building Tauri apps, with the targets for the
#' architectures you build for: the Rust version shinytauri pins, or another
#' one. It needs no admin rights, and it does not change `PATH` or your shell
#' profile.
#'
#' @details
#' Takes the first of these that applies:
#'
#' 1. The toolchain and its targets are already in the shinytauri cache: it
#'    installs nothing.
#' 2. The shinytauri cache has its own rustup: that rustup installs the
#'    toolchain and its targets into the cache.
#' 3. `use_system_rustup` is `TRUE` and this machine has a rustup: that rustup
#'    installs them, into its own `~/.rustup`.
#' 4. Otherwise it downloads `rustup-init`, the rustup release shinytauri pins,
#'    checks it against the SHA-256 checksum published beside it, and runs it
#'    to install rustup and the toolchain into the shinytauri cache.
#'
#' On Windows, Rust links programs with the Microsoft C++ Build Tools, so
#' `install_rust()` stops before it downloads anything when they are missing.
#'
#' @param version Character string or `NULL`. The Rust toolchain to install:
#'   `NULL` for the version shinytauri pins, a version such as `"1.100.1"`, or
#'   `"stable"`.
#' @param arch Character vector or `NULL`. Architectures to build for, `"x64"`
#'   or `"arm64"`; their Rust targets for this operating system are added.
#'   `NULL` is this machine's architecture.
#' @param force Logical. Whether to delete the Rust that shinytauri cached, and
#'   only that, then install again. Default is `FALSE`.
#' @param use_system_rustup Logical. Whether to use a rustup already on this
#'   machine, which installs into its own `~/.rustup`. `FALSE` installs rustup
#'   into the shinytauri cache instead. Default is `TRUE`.
#' @param verbose Logical. Whether to print progress messages. Default is
#'   `TRUE`.
#'
#' @return Invisibly, the path to the toolchain's `bin` directory, which holds
#'   `cargo` and `rustc`.
#'
#' @seealso [install_tauri_cli()], [install_r_portable()]
#'
#' @examplesIf interactive()
#' # Install the pinned Rust for this machine
#' install_rust()
#'
#' # Add the Intel target too, for a universal macOS build
#' install_rust(arch = c("arm64", "x64"))
#'
#' # Install rustup into the shinytauri cache even when one is installed
#' install_rust(use_system_rustup = FALSE)
#'
#' @export
install_rust <- function(version = NULL, arch = NULL, force = FALSE,
                         use_system_rustup = TRUE, verbose = TRUE) {
  version <- version %||% SHINYTAURI_DEFAULTS$runtime_versions$rust
  if (!is.character(version) || length(version) != 1 || is.na(version) ||
      !grepl(RUST_VERSION_PATTERN, version)) {
    cli::cli_abort(c(
      "Invalid Rust version: {.val {version}}",
      "i" = "Use {.code version = \"stable\"}, a version such as {.code version = \"1.100.1\"}, or {.code version = NULL} for the pinned Rust"
    ), class = "shinytauri_invalid_rust_version")
  }

  platform <- detect_current_platform()
  host <- rust_target_triple()
  targets <- rust_target_triple(platform, arch %||% detect_current_arch())
  extra <- setdiff(targets, host)

  if (identical(platform, "win") && is.null(find_msvc())) {
    cli::cli_abort(c(
      "The Microsoft C++ Build Tools are required but not found",
      "i" = "Install the {.emph Desktop development with C++} workload from {.url https://visualstudio.microsoft.com/visual-cpp-build-tools/}, then run {.code shinytauri::install_rust()} again"
    ), class = "shinytauri_msvc_missing")
  }

  cache <- cache_dir()
  home <- rust_managed_home()
  if (force) unlink(fs::path(cache, "rust"), recursive = TRUE)

  toolchain_dir <- fs::path(home$rustup_home, "toolchains", paste0(version, "-", host))
  bin <- fs::path(toolchain_dir, "bin")
  cargo <- fs::path(bin, exe_name("cargo"))
  managed <- fs::file_exists(home$rustup)

  # (a) Already in the cache, with every target
  if (managed && fs::file_exists(cargo) && all(targets %in% rust_installed_targets(toolchain_dir))) {
    if (verbose) {
      cli::cli_alert_info("Rust {version} already installed at {.path {bin}}")
      cli::cli_alert_info("Use {.code force = TRUE} to reinstall")
    }
    return(invisible(bin))
  }

  if (verbose) {
    cli::cli_h1("Installing Rust {version}")
    cli::cli_alert_info("Platform: {platform}")
    cli::cli_alert_info("Targets: {.val {targets}}")
  }

  managed_env <- c("current", RUSTUP_HOME = as.character(home$rustup_home),
                   CARGO_HOME = as.character(home$cargo_home))
  system_rustup <- if (!managed && use_system_rustup) find_system_rustup()

  if (managed) {
    # (b) The rustup that an earlier install put in the cache
    rustup_install_toolchain(home$rustup, version, extra, env = managed_env, verbose = verbose)
  } else if (!is.null(system_rustup)) {
    # (c) This machine's rustup, which installs into its own home
    if (verbose) cli::cli_alert_info("Using the rustup at {.path {system_rustup}}")
    rustup_install_toolchain(system_rustup, version, extra, verbose = verbose)
    bin <- rustup_toolchain_bin(system_rustup, version)
    if (is.null(bin)) {
      cli::cli_abort(c(
        "rustup finished, but it does not have Rust {version}",
        "x" = "rustup: {.path {system_rustup}}",
        "i" = "Run {.code shinytauri::install_rust(use_system_rustup = FALSE)} to install Rust into the shinytauri cache instead"
      ), class = "shinytauri_rust_install_failed")
    }
  } else {
    # (d) rustup-init installs rustup and the toolchain into the cache
    download_dir <- tempfile("rustup-init-")
    dir.create(download_dir)
    on.exit(unlink(download_dir, recursive = TRUE), add = TRUE)
    rustup_init <- download_rustup_init(host, download_dir, verbose = verbose)
    result <- run_toolchain_install(
      rustup_init,
      c("-y", "--no-modify-path", "--profile", "minimal",
        "--default-toolchain", version, "--default-host", host,
        if (length(extra)) c("--target", paste(extra, collapse = ","))),
      env = c(managed_env, RUSTUP_INIT_SKIP_PATH_CHECK = "yes"),
      verbose = verbose
    )
    if (result$status != 0) {
      cli::cli_abort(c(
        "rustup-init could not install Rust {version}",
        local_r_output_bullets(result$stderr, "Last lines of rustup-init's output:", n = 20),
        "i" = "Fix what rustup-init reports, then run {.code shinytauri::install_rust()} again"
      ), class = "shinytauri_rust_install_failed")
    }
  }

  # (b) and (d) installed into the cache
  if (is.null(system_rustup) && !fs::file_exists(cargo)) {
    cli::cli_abort(c(
      "rustup finished, but Rust {version} has no {.file {exe_name('cargo')}}",
      "x" = "Looked in {.path {bin}}",
      "i" = "Run {.code shinytauri::install_rust(force = TRUE)} to install it again"
    ), class = "shinytauri_rust_install_failed")
  }

  if (verbose) {
    cli::cli_alert_success("Rust {version} installed successfully")
    cli::cli_alert_info("Location: {.path {bin}}")
    cli::cli_alert_info("shinytauri will automatically use this installation")
  }
  invisible(bin)
}
