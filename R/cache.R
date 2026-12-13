#' Get or create the cache directory path
#'
#' Returns the path where shinytauri stores downloaded runtimes and
#' toolchains (R, Python, Rust, the Tauri CLI) and Cargo's build cache. By
#' default, the directory is created if it doesn't already exist. Pass
#' `create = FALSE` to query the path without side effects.
#'
#' @param create Logical. Whether to create the directory if it doesn't
#'   exist. Default is TRUE.
#'
#' @return Character string. Absolute path to the cache directory,
#'   typically `~/.cache/shinytauri/assets` on Linux,
#'   `~/Library/Caches/shinytauri/assets` on macOS, or
#'   `%LOCALAPPDATA%/shinytauri/shinytauri/Cache/assets` on Windows.
#'
#' @section Cache Layout:
#' Each kind of cached asset has its own folder:
#' ```bash
#' assets/
#' |-- r/<platform>/<arch>/<version>/
#' |-- python/<platform>/<arch>/<version>/
#' |-- rust/rustup/ and rust/cargo/            RUSTUP_HOME and CARGO_HOME of install_rust()
#' |-- tauri-cli/<platform>/<arch>/<version>/
#' |-- cargo-target/<tauri-version>/<target-triple>/target/   (macOS and Linux)
#' %LOCALAPPDATA%/shinytauri/ct/<tauri-version>/target/<target-triple>/   (Windows)
#' ```
#'
#' On Windows, Cargo's build cache is outside the cache directory, where its
#' paths are shorter: with Windows' long paths off, every path must stay
#' under 260 characters.
#' [cache_info()], [cache_remove()] and [cache_clear()] treat it as part of
#' the cache.
#'
#' Use [cache_info()] to see what's actually installed with disk usage.
#'
#' @examples
#' # Query the cache path without creating it
#' cache_dir(create = FALSE)
#'
#' # Get or create the cache directory (writes to the user cache dir)
#' if (interactive()) {
#'   cache_dir()
#' }
#'
#' @seealso [cache_info()] to see what's cached, [cache_clear()] to
#'   remove cached assets, [cache_remove()] to remove a specific version.
#' @export
cache_dir <- function(create = TRUE) {
  cache_dir <- path.expand(fs::path(rappdirs::user_cache_dir("shinytauri"), "assets"))
  if (create && !fs::dir_exists(cache_dir)) {
    fs::dir_create(cache_dir, recurse = TRUE)
  }
  cache_dir
}

#' Get path to cached R installation
#'
#' Creates the path to a specific R installation in the cache based on version, 
#' platform, and architecture.
#'
#' @param version Character string. R version (e.g., "4.1.0").
#' @param platform Character string. Target platform ("win", "mac", or "linux").
#' @param arch Character string. Target architecture ("x64" or "arm64").
#'
#' @return Character string. The path to the cached R installation for the 
#'         specified version, platform, and architecture.
#'
#' @section Details:
#' The path is structured as `cache_dir()/r/[platform]/[arch]/[version]`.
#' This function does not check if the installation exists at that location.
#'
#' @keywords internal
cache_r_path <- function(version, platform, arch) {
  fs::path(cache_dir(), "r", platform, arch, version)
}

#' Show cached runtime information
#'
#' Lists everything in the cache (R and Python runtimes, Rust toolchains,
#' Tauri CLIs and Cargo build caches) with their versions, platforms,
#' architectures, and disk usage. Modeled after `shinylive::assets_info()`.
#'
#' A Rust toolchain's `version` is its rustup channel, such as `"1.100.1"` or
#' `"stable"`; a Cargo build cache's `version` is the Tauri version of the
#' apps built into it. Folders outside the layouts that [cache_dir()]
#' describes are not listed: rustup's own folders, toolchains for other
#' targets, a Tauri CLI install that did not finish.
#'
#' On Windows the Cargo build caches are outside the cache directory (see
#' [cache_dir()]); they are listed, and counted in the total, all the same.
#'
#' Sizing a Cargo build cache walks tens of thousands of files and can take
#' seconds.
#'
#' @param quiet Logical. If TRUE, suppresses console output and returns
#'   the results invisibly. Default is FALSE.
#'
#' @return A data frame (returned invisibly) with columns:
#'   `runtime` (character), `version` (character),
#'   `platform` (character), `arch` (character),
#'   `size` (character, human-readable), and `path` (character).
#'
#' @examples
#' # Programmatic access (safe to run -- just inspects the cache dir)
#' df <- cache_info(quiet = TRUE)
#' nrow(df)  # number of cached runtimes
#'
#' # Pretty-print the cache contents
#' cache_info()
#'
#' @seealso [cache_clear()] to remove cached assets, [cache_dir()] for
#'   the cache location.
#' @export
cache_info <- function(quiet = FALSE) {
  dir <- cache_dir(create = FALSE)
  df <- cache_entries(dir)
  df$size <- vapply(df$path, format_dir_size, character(1), USE.NAMES = FALSE)
  df <- df[c("runtime", "version", "platform", "arch", "size", "path")]

  if (nrow(df) == 0) {
    if (!quiet) cli::cli_alert_info("No cached assets found")
    return(invisible(df))
  }

  if (!quiet) {
    cli::cli_h2("Cached shinytauri assets")
    cli::cli_alert_info("Cache directory: {.path {dir}}")
    cat("\n")
    for (rt in unique(df$runtime)) {
      sub <- df[df$runtime == rt, , drop = FALSE]
      cli::cli_h3(CACHE_LABELS[[rt]])
      for (i in seq_len(nrow(sub))) {
        cli::cli_bullets(c(
          "*" = "{sub$version[i]} ({sub$platform[i]}/{sub$arch[i]}) {cli::col_silver(sub$size[i])}"
        ))
      }
    }
    cat("\n")
    total <- format_dir_size(c(dir, windows_target_root()))
    cli::cli_alert_info("Total cache size: {total}")
  }

  invisible(df)
}

# What cache_info() and cache_remove() call each kind of cached asset
CACHE_LABELS <- c(
  r = "R",
  python = "Python",
  rust = "Rust",
  "tauri-cli" = "Tauri CLI",
  "cargo-target" = "Cargo build cache"
)

#' List the entries in the cache
#'
#' Reads the layouts that [cache_dir()] describes and skips every other
#' folder in them, such as rustup's `downloads/`, a musl toolchain, the
#' `<version>.staging-<pid>` folder of a Tauri CLI install that did not
#' finish, or a `release/` folder in place of a target triple. On Windows it
#' also reads the Cargo build caches in [windows_target_root()].
#'
#' @param dir Character string. The cache directory; it need not exist.
#' @return A data frame with one row per entry and the columns `runtime`,
#'   `version`, `platform`, `arch` and `path`.
#' @keywords internal
cache_entries <- function(dir) {
  subdirs <- function(path) list.dirs(path, full.names = TRUE, recursive = FALSE)
  rows <- function(runtime, path, version, platform, arch) {
    data.frame(
      runtime = rep(runtime, length(path)), version = version,
      platform = platform, arch = arch, path = path,
      stringsAsFactors = FALSE
    )
  }
  field <- function(parts, name) vapply(parts, `[[`, character(1), name)

  # <runtime>/<platform>/<arch>/<version>/
  generic <- function(runtime, version_pattern = "") {
    path <- subdirs(subdirs(subdirs(fs::path(dir, runtime))))
    path <- path[grepl(version_pattern, basename(path))]
    rows(
      runtime, path, basename(path),
      basename(dirname(dirname(path))), basename(dirname(path))
    )
  }

  # rust/rustup/toolchains/<channel>-<triple>/
  toolchains <- subdirs(fs::path(dir, "rust", "rustup", "toolchains"))
  parts <- lapply(basename(toolchains), split_toolchain_name)
  keep <- vapply(parts, function(p) !is.null(p$channel), logical(1))
  parts <- parts[keep]
  toolchains <- toolchains[keep]
  rust <- rows(
    "rust", toolchains, field(parts, "channel"),
    field(parts, "platform"), field(parts, "arch")
  )

  # cargo-target/<tauri-version>/<triple>/, and on Windows
  # <windows_target_root()>/<tauri-version>/target/<triple>/
  targets <- subdirs(subdirs(fs::path(dir, "cargo-target")))
  versions <- basename(dirname(targets))
  windows_root <- windows_target_root()
  if (!is.null(windows_root)) {
    outside <- subdirs(fs::path(subdirs(windows_root), "target"))
    targets <- c(targets, outside)
    versions <- c(versions, basename(dirname(dirname(outside))))
  }
  parts <- lapply(basename(targets), split_toolchain_name)
  keep <- vapply(parts, function(p) !is.null(p) && is.null(p$channel), logical(1))
  parts <- parts[keep]
  targets <- targets[keep]
  cargo_target <- rows(
    "cargo-target", targets, versions[keep],
    field(parts, "platform"), field(parts, "arch")
  )

  rbind(
    generic("r"),
    generic("python"),
    rust,
    generic("tauri-cli", "^[0-9]+\\.[0-9]+\\.[0-9]+$"),
    cargo_target
  )
}

#' Format directory size as human-readable string
#' @param path Directory paths. Their sizes are added up; a missing one
#'   counts as empty.
#' @return Character string like "142 MB".
#' @keywords internal
format_dir_size <- function(path) {
  path <- path[fs::dir_exists(path)]
  if (length(path) == 0) return("0 B")
  files <- fs::dir_ls(path, recurse = TRUE, type = "file")
  if (length(files) == 0) return("0 B")
  total <- sum(fs::file_size(files))
  format(total, units = "auto")
}

#' Remove a specific cached runtime version
#'
#' Removes a single cached runtime version instead of clearing the
#' entire cache. Use [cache_info()] to see what's available.
#'
#' `"rust"` removes a toolchain from the cache's own rustup, together with
#' rustup's update hash for it; a system rustup is never touched.
#' `"cargo-target"` removes the build cache of one Tauri version for one
#' target, and the next build of an app for that target compiles Tauri again.
#' On Windows, the build scripts and macros that every target shares stay
#' until `cache_clear("cargo-target")`.
#'
#' @param runtime Character string. One of `"r"`, `"python"`, `"rust"`,
#'   `"tauri-cli"` or `"cargo-target"`.
#' @param version Character string. Version to remove, as [cache_info()]
#'   reports it (e.g., `"4.5.3"`, `"3.14.6"`, `"1.100.1"`, `"2.13.0"`): the
#'   channel for `"rust"`, the Tauri version for `"cargo-target"`. An empty
#'   string or a path such as `".."` is an error, not a wider removal.
#' @param platform Character string. Platform (`"win"`, `"mac"`,
#'   or `"linux"`). Required for all runtimes.
#'   Use the same canonical names that [cache_info()] reports in the
#'   `platform` column.
#' @param arch Character string. Architecture (`"x64"` or `"arm64"`).
#'   Required for all runtimes.
#'
#' @return Invisibly returns TRUE if removed, FALSE if not found.
#'
#' @examplesIf interactive()
#' # Remove a specific R version
#' cache_remove("r", "4.4.0", "mac", "arm64")
#'
#' # Remove a cached Python version
#' cache_remove("python", "3.14.6", "win", "x64")
#'
#' # Remove a Rust toolchain that install_rust() put in the cache
#' cache_remove("rust", "1.100.1", "mac", "arm64")
#'
#' # Remove a cached Tauri CLI version
#' cache_remove("tauri-cli", "2.13.0", "linux", "x64")
#'
#' # Remove the Windows x64 build cache of Tauri 2.13.0 apps
#' cache_remove("cargo-target", "2.13.0", "win", "x64")
#'
#' @seealso [cache_info()] to list cached versions, [cache_clear()] to
#'   remove all cached assets of a type.
#' @export
cache_remove <- function(runtime = c("r", "python", "rust", "tauri-cli", "cargo-target"),
                         version, platform = NULL, arch = NULL) {
  runtime <- match.arg(runtime)
  dir <- cache_dir(create = FALSE)
  windows_root <- windows_target_root()

  if (!any(fs::dir_exists(c(dir, windows_root)))) {
    cli::cli_alert_info("Cache directory doesn't exist: nothing to remove")
    return(invisible(FALSE))
  }

  if (is.null(platform) || is.null(arch)) {
    cli::cli_abort(c(
      "Both {.arg platform} and {.arg arch} are required to remove {.val {runtime}}",
      "i" = "Example: {.code cache_remove(\"{runtime}\", \"{version}\", \"mac\", \"arm64\")}",
      "i" = "Run {.code cache_info()} to list available versions"
    ), class = "shinytauri_cache_target_required")
  }

  # Each argument becomes one component of the path that is deleted, so each
  # must be one plain name: fs::path() drops an empty version, which would
  # name every cached version of the platform, and ".." climbs out of it.
  if (!is.character(version) || length(version) != 1L || is.na(version) ||
      !grepl("^[0-9A-Za-z][0-9A-Za-z._+-]*$", version)) {
    cli::cli_abort(c(
      if (is.character(version)) {
        "{.arg version} must be one version name such as {.val 2.13.0}, not {.val {version}}"
      } else {
        "{.arg version} must be one version name such as {.val 2.13.0}, not {.obj_type_friendly {version}}"
      },
      "i" = "Run {.code cache_info()} to list the cached versions"
    ), class = "shinytauri_invalid_cache_target")
  }
  valid <- list(
    platform = SHINYTAURI_DEFAULTS$valid_platforms,
    arch = SHINYTAURI_DEFAULTS$valid_architectures
  )
  for (arg in names(valid)) {
    value <- if (arg == "platform") platform else arch
    if (!is.character(value) || length(value) != 1L || !value %in% valid[[arg]]) {
      cli::cli_abort(c(
        "{.arg {arg}} must be {.or {.val {valid[[arg]]}}}, not {.val {value}}",
        "i" = "Run {.code cache_info()} to list the cached platforms and architectures"
      ), class = "shinytauri_invalid_cache_target")
    }
  }

  hash <- NULL
  if (runtime == "rust") {
    rustup_home <- rust_managed_home()$rustup_home
    toolchain <- paste0(version, "-", rust_target_triple(platform, arch))
    target <- fs::path(rustup_home, "toolchains", toolchain)
    hash <- fs::path(rustup_home, "update-hashes", toolchain)
  } else if (runtime == "cargo-target") {
    triple <- rust_target_triple(platform, arch)
    # Inside the cache, the <triple> folder holds the target folder. On
    # Windows the target folder holds it, beside the host's output that
    # every target shares.
    target <- if (is.null(windows_root)) {
      fs::path_dir(cargo_target_dir(version, triple))
    } else {
      fs::path(cargo_target_dir(version, triple), triple)
    }
  } else {
    target <- fs::path(dir, runtime, platform, arch, version)
  }

  if (!fs::dir_exists(target)) {
    cli::cli_alert_warning("Not found in cache: {.path {target}}")
    return(invisible(FALSE))
  }

  fs::dir_delete(target)
  if (!is.null(hash) && fs::file_exists(hash)) fs::file_delete(hash)
  label <- CACHE_LABELS[[runtime]]
  cli::cli_alert_success("Removed {label} {version} ({platform}/{arch}) from cache")
  invisible(TRUE)
}

#' Clear the asset cache
#'
#' Removes cached runtimes, toolchains and build caches from the cache
#' directory.
#'
#' @param what Character string specifying what to clear. One of
#'   `"all"`, `"r"`, `"python"`, `"rust"`, `"tauri-cli"` or `"cargo-target"`.
#'
#' @return Invisibly returns NULL.
#'
#' @section Details:
#' Use this function to free disk space or force re-downloading of assets:
#' \itemize{
#'   \item `"r"`: Removes only cached R installations
#'   \item `"python"`: Removes only cached Python installations
#'   \item `"rust"`: Removes the Rust that [install_rust()] put in the
#'     cache: its rustup, its toolchains and the crates Cargo downloaded for
#'     them. A system rustup is not touched.
#'   \item `"tauri-cli"`: Removes only cached Tauri CLIs
#'   \item `"cargo-target"`: Removes Cargo's build cache, so the next build
#'     of each app compiles Tauri and its dependencies again. On Windows that
#'     includes `%LOCALAPPDATA%/shinytauri/ct`, outside the cache directory.
#'   \item `"all"`: Removes all cached assets
#' }
#' If neither the cache directory nor, on Windows, the build cache outside it
#' exists, a message is shown and nothing is done.
#'
#' @examplesIf interactive()
#' # Clear everything in the cache
#' cache_clear()
#'
#' # Clear only R installations
#' cache_clear("r")
#'
#' # Clear only Python installations
#' cache_clear("python")
#'
#' # Clear only the Rust that install_rust() put in the cache
#' cache_clear("rust")
#'
#' # Clear only Tauri CLIs
#' cache_clear("tauri-cli")
#'
#' # Clear only Cargo's build cache
#' cache_clear("cargo-target")
#'
#' @export
cache_clear <- function(what = c("all", "r", "python", "rust", "tauri-cli", "cargo-target")) {
  what <- match.arg(what)
  dir <- cache_dir(create = FALSE)
  windows_root <- windows_target_root()

  if (!any(fs::dir_exists(c(dir, windows_root)))) {
    cli::cli_alert_info("Cache directory doesn't exist: nothing to clear")
    return(invisible(NULL))
  }

  cleared <- c(
    r = "Cleared R installation cache",
    python = "Cleared Python installation cache",
    rust = "Cleared Rust toolchain cache",
    "tauri-cli" = "Cleared Tauri CLI cache",
    "cargo-target" = "Cleared Cargo build cache"
  )
  for (subtree in names(cleared)) {
    paths <- fs::path(dir, subtree)
    if (subtree == "cargo-target") paths <- c(paths, windows_root)
    paths <- paths[fs::dir_exists(paths)]
    if (what %in% c("all", subtree) && length(paths) > 0) {
      fs::dir_delete(paths)
      cli::cli_alert_success(cleared[[subtree]])
    }
  }

  invisible(NULL)
}
