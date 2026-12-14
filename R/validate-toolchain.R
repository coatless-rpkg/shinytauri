#' Check the Rust toolchain a build would use
#'
#' Finds the toolchain with [rust_toolchain()], asks it for its versions and
#' targets with [rust_toolchain_probe()], and aborts with the fix when it
#' cannot build.
#'
#' @details
#' Checks, in order, that the Rust:
#'
#' 1. is found;
#' 2. is installed in the rustup that was found;
#' 3. answers `rustc --version` and `cargo --version`;
#' 4. is the version `rust.version` asks for, when that is a number and the
#'    Rust was found on `PATH` (see [rust_version_differs()]); a rustup
#'    selects the version by name;
#' 5. is `RUST_MIN_VERSION` or newer (a version that cannot be read passes);
#' 6. has every target in `targets` installed.
#'
#' With `rust.version` set, a fix that installs Rust passes it as
#' `install_rust(version =)`: `install_rust()` alone installs the pin, which a
#' set `rust.version` would not select.
#'
#' @param targets Character vector. Rust target triples for this platform,
#'   such as [rust_target_triple()] returns, or `NULL` for this machine's.
#' @param config List. The app's configuration; `config$rust$version` selects
#'   the toolchain.
#' @return Invisibly, `list(source, toolchain, version, cargo_version, targets,
#'   bin_dir)`: `source`, `toolchain` and `bin_dir` from [rust_toolchain()],
#'   `version` and `cargo_version` from `rustc --version` and
#'   `cargo --version`, and `targets`, the targets the toolchain has
#'   installed. Aborts with class `shinytauri_rust_not_found`,
#'   `shinytauri_rust_too_old` or `shinytauri_rust_target_missing`.
#' @keywords internal
validate_rust_toolchain <- function(targets = NULL, config = list()) {
  version <- config$rust$version
  pin <- SHINYTAURI_DEFAULTS$runtime_versions$rust
  install <- if (is.null(version)) {
    "shinytauri::install_rust()"
  } else {
    paste0("shinytauri::install_rust(version = \"", version, "\")")
  }

  # 1. Found
  rust <- rust_toolchain(version)
  if (is.null(rust)) {
    cli::cli_abort(c(
      "Rust is required but not found",
      "i" = "Install it, without admin rights, with: {.code {install}}",
      "i" = "Or install rustup from {.url https://rustup.rs/}"
    ), class = "shinytauri_rust_not_found")
  }

  # 2. Installed in the rustup that was found
  toolchain <- rust$toolchain
  bin_dir <- rust$bin_dir
  if (is.null(bin_dir)) {
    if (!is.null(version)) {
      cli::cli_abort(c(
        "Rust toolchain {.val {version}}, set by {.field rust.version}, is not installed",
        "i" = "Install it with: {.code {install}}"
      ), class = "shinytauri_rust_not_found")
    }
    cli::cli_abort(c(
      if (is.null(toolchain)) {
        "rustup has no default Rust toolchain"
      } else {
        "rustup's default toolchain {.val {toolchain}} is not installed"
      },
      "i" = "Install the pinned toolchain with: {.code shinytauri::install_rust()}"
    ), class = "shinytauri_rust_not_found")
  }

  # 3. Runs
  probe <- rust_toolchain_probe(rust)
  found <- probe$rustc
  if (is.null(found)) {
    cli::cli_abort(c(
      "Rust was found in {.path {bin_dir}}, but {.code rustc --version} failed",
      "i" = "Install a working copy with: {.code {install}}"
    ), class = "shinytauri_rust_not_found")
  }
  if (is.null(probe$cargo)) {
    cli::cli_abort(c(
      "Rust was found in {.path {bin_dir}}, but {.code cargo --version} failed",
      "i" = "Install a working copy with: {.code {install}}"
    ), class = "shinytauri_rust_not_found")
  }

  # 4. Matches rust.version: a rustup selects it by name, PATH does not
  if (identical(rust$source, "path") && !is.null(version) &&
      rust_version_differs(found, version)) {
    cli::cli_abort(c(
      "{.field rust.version} asks for Rust {version}, but the Rust on PATH is {found}",
      "i" = "Install Rust {version} with: {.code {install}}"
    ), class = "shinytauri_rust_not_found")
  }

  # 5. Minimum
  if (isTRUE(numeric_version(found, strict = FALSE) < RUST_MIN_VERSION)) {
    fix <- if (!is.null(version)) {
      c("i" = "Set {.field rust.version} to {RUST_MIN_VERSION} or newer, or remove it")
    } else {
      c(
        "i" = "Install a current version with: {.code shinytauri::install_rust()}",
        "i" = switch(rust$source,
                     rustup = "Or update it with: {.code rustup update}",
                     path = "Or update the Rust your system package manager installed")
      )
    }
    cli::cli_abort(c("Rust {found} is too old; {RUST_MIN_VERSION} or newer is required", fix),
                   class = "shinytauri_rust_too_old")
  }

  # 6. Targets
  targets <- targets %||% rust_target_triple()
  missing <- setdiff(targets, probe$targets)
  if (length(missing) > 0) {
    if (identical(rust$source, "path")) {
      fix <- "This Rust has no rustup, so it cannot add targets; {.code {install}} installs one that can"
    } else {
      add <- if (identical(rust$source, "managed")) {
        archs <- vapply(missing, function(triple) split_toolchain_name(triple)$arch,
                        character(1), USE.NAMES = FALSE)
        channel <- split_toolchain_name(toolchain)$channel
        paste0("shinytauri::install_rust(",
               if (!identical(channel, pin)) paste0("version = \"", channel, "\", "),
               "arch = ", deparse(archs), ")")
      } else {
        paste("rustup target add", paste(missing, collapse = " "), "--toolchain", toolchain)
      }
      fix <- "Add {cli::qty(missing)}{?it/them} with: {.code {add}}"
    }
    cli::cli_abort(c(
      "The Rust target{?s} {.val {missing}} {?is/are} not installed",
      "i" = fix
    ), class = "shinytauri_rust_target_missing")
  }

  invisible(list(
    source = rust$source,
    toolchain = toolchain,
    version = found,
    cargo_version = probe$cargo,
    targets = probe$targets,
    bin_dir = bin_dir
  ))
}

#' Whether a Rust version differs from the one rust.version gives
#'
#' Compares only the components `wanted` gives, so `"1.94"` matches any
#' 1.94.x: rustup resolves `"1.94"` to the newest 1.94 patch.
#'
#' @param found Character string. The version `rustc --version` reported, such
#'   as `"1.100.1"`.
#' @param wanted Character string. The `rust.version` setting, such as
#'   `"1.94"`, `"1.100.1"` or `"stable"`.
#' @return `TRUE` when they differ. `FALSE` when they match, or when either is
#'   not a version number, such as `"stable"`.
#' @keywords internal
rust_version_differs <- function(found, wanted) {
  found <- unlist(numeric_version(found, strict = FALSE))
  wanted <- unlist(numeric_version(wanted, strict = FALSE))
  if (length(found) == 0 || length(wanted) == 0) return(FALSE)
  !identical(found[seq_along(wanted)], wanted)
}

#' Check the Tauri CLI a build would use
#'
#' @return Invisibly, `list(path, version)`: the CLI that
#'   [tauri_cli_executable()] finds, and the version it reports. Aborts with
#'   class `shinytauri_tauri_cli_not_found` when there is none, and
#'   `shinytauri_tauri_cli_incompatible` when it reports no version or one
#'   whose major version is not `TAURI_MAJOR`.
#' @keywords internal
validate_tauri_cli <- function() {
  path <- tauri_cli_executable()
  if (is.null(path)) {
    cli::cli_abort(c(
      "The Tauri CLI is not installed",
      "i" = "{.fn export} installs it when it builds, or install it now with: {.code shinytauri::install_tauri_cli()}"
    ), class = "shinytauri_tauri_cli_not_found")
  }

  version <- tauri_cli_version(path)
  if (is.null(version)) {
    cli::cli_abort(c(
      "The Tauri CLI at {.path {path}} did not report its version",
      "i" = "Reinstall it with: {.code shinytauri::install_tauri_cli(force = TRUE)}"
    ), class = "shinytauri_tauri_cli_incompatible")
  }
  if (!is_tauri_major(version)) {
    cli::cli_abort(c(
      "Tauri CLI {version} at {.path {path}} is not a Tauri {TAURI_MAJOR} CLI",
      "i" = "Install the Tauri {TAURI_MAJOR} CLI with: {.code shinytauri::install_tauri_cli()}"
    ), class = "shinytauri_tauri_cli_incompatible")
  }

  invisible(list(path = path, version = version))
}

#' Check the platform's build tools
#'
#' On macOS, the Xcode Command Line Tools ([xcode_clt_path()]); on Windows,
#' the Microsoft C++ Build Tools ([find_msvc()]), and clang
#' ([find_arm64_clang()]) when `arch` holds `"arm64"`; on Linux, the
#' required packages ([check_linux_build_deps()]), with the app indicator
#' library among them for an app with a tray. An optional Linux package that
#' is missing does not fail the check.
#'
#' @param platform Character string. `"mac"`, `"win"` or `"linux"`.
#' @param os_release Character string. Path to the os-release file, which
#'   names the Linux distribution.
#' @param arch Character vector. The architectures the build is for, such as
#'   `c("x64", "arm64")`.
#' @param tray Logical. Whether the app has a tray. Only Linux reads it.
#' @return Invisibly, `list(platform, tool)`, where `tool` is
#'   `"Xcode Command Line Tools"`, `"Microsoft C++ Build Tools at <path>"` or
#'   `"Linux packages"`. Aborts with class `shinytauri_xcode_missing`,
#'   `shinytauri_msvc_missing`, `shinytauri_clang_missing` or
#'   `shinytauri_linux_deps_missing`.
#' @keywords internal
validate_platform_build_tools <- function(platform = detect_current_platform(),
                                          os_release = "/etc/os-release",
                                          arch = detect_current_arch(),
                                          tray = FALSE) {
  tool <- switch(platform,
    mac = {
      if (is.null(xcode_clt_path())) {
        cli::cli_abort(c(
          "Xcode Command Line Tools are required but not found",
          "i" = "Install them with: {.code xcode-select --install}"
        ), class = "shinytauri_xcode_missing")
      }
      "Xcode Command Line Tools"
    },
    win = {
      msvc <- find_msvc()
      if (is.null(msvc)) {
        cli::cli_abort(c(
          "The Microsoft C++ Build Tools are required but not found",
          "i" = "Install the {.emph Desktop development with C++} workload from {.url https://visualstudio.microsoft.com/visual-cpp-build-tools/}"
        ), class = "shinytauri_msvc_missing")
      }
      paste0("Microsoft C++ Build Tools at ", msvc)
    },
    linux = {
      deps <- check_linux_build_deps(os_release, tray = tray)
      if (length(deps$missing) > 0) {
        labels <- linux_build_dep_labels(deps$missing)
        hint <- deps$hint
        requirements <- deps$requirements
        cli::cli_abort(c(
          "Building on Linux needs packages that are missing: {labels}",
          "i" = if (!is.null(hint)) {
            "Install them with: {.code {hint}}"
          } else {
            "Install the packages that provide: {requirements}"
          }
        ), class = "shinytauri_linux_deps_missing")
      }
      "Linux packages"
    }
  )
  # ring compiles its C code with clang for Windows on ARM64.
  if (identical(platform, "win") && "arm64" %in% arch && is.null(find_arm64_clang())) {
    cli::cli_abort(c(
      "clang is required to build for Windows on ARM64 but was not found",
      "i" = "Add Visual Studio's {.path VC\\Tools\\Llvm\\x64\\bin} (or {.path ARM64\\bin}) folder to PATH, or install LLVM with its add-to-PATH option."
    ), class = "shinytauri_clang_missing")
  }
  invisible(list(platform = platform, tool = tool))
}

#' Find the clang that a Windows ARM64 build would use
#'
#' ring builds its C code for Windows on ARM64 with clang. The cc crate
#' takes the compiler from the first of `CC_aarch64-pc-windows-msvc`,
#' `CC_aarch64_pc_windows_msvc`, `HOST_CC` (on an ARM64 machine) or
#' `TARGET_CC` (on an x64 one, which cross-compiles) and `CC` that is set.
#' ring keeps that compiler when it is a clang, and otherwise runs `clang`
#' from PATH. `clang-cl` is not a clang here.
#'
#' @param host_arch Character string. The architecture of this machine,
#'   `"x64"` or `"arm64"`.
#' @return Character string. The clang on PATH, or the value of the variable
#'   that names a clang. `NULL` when there is none.
#' @keywords internal
find_arm64_clang <- function(host_arch = detect_current_arch()) {
  on_path <- unname(Sys.which("clang"))
  if (nzchar(on_path)) {
    return(on_path)
  }
  vars <- c("CC_aarch64-pc-windows-msvc", "CC_aarch64_pc_windows_msvc",
            if (identical(host_arch, "arm64")) "HOST_CC" else "TARGET_CC",
            "CC")
  values <- Sys.getenv(vars, unset = NA)
  values <- values[!is.na(values)]
  if (length(values) == 0) {
    return(NULL)
  }
  cc <- unname(values[[1]])
  name <- tolower(sub("\\.exe$", "", basename(cc), ignore.case = TRUE))
  if (startsWith(name, "clang") && name != "clang-cl") cc
}
