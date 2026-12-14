# Rust's name for each platform's operating system and ABI, and for each
# architecture: the two halves of a target triple such as aarch64-apple-darwin
RUST_TRIPLE_OS <- c(mac = "apple-darwin", win = "pc-windows-msvc", linux = "unknown-linux-gnu")
RUST_TRIPLE_CPU <- c(arm64 = "aarch64", x64 = "x86_64")

#' Name an executable for a platform
#'
#' @param name Character vector. Executable names without an extension.
#' @param platform Character string. `"mac"`, `"win"` or `"linux"`.
#' @return `name`, with `".exe"` appended on Windows.
#' @keywords internal
exe_name <- function(name, platform = detect_current_platform()) {
  if (identical(platform, "win")) paste0(name, ".exe") else name
}

#' Rust target triples for a platform and its architectures
#'
#' @param platform Character string. `"mac"`, `"win"` or `"linux"`.
#' @param arch Character vector. `"x64"` or `"arm64"`.
#' @return Character vector, one triple per element of `arch`, such as
#'   `"aarch64-apple-darwin"`. Aborts with class
#'   `shinytauri_unsupported_target` for any other platform or architecture.
#' @keywords internal
rust_target_triple <- function(platform = detect_current_platform(),
                               arch = detect_current_arch()) {
  if (!is.character(platform) || length(platform) != 1 ||
      !platform %in% names(RUST_TRIPLE_OS) ||
      !is.character(arch) || !all(arch %in% names(RUST_TRIPLE_CPU))) {
    cli::cli_abort(
      c(
        "No Rust target for platform {.val {platform}} and architecture {.val {arch}}",
        "i" = "Use platform {.or {.val {names(RUST_TRIPLE_OS)}}} and architecture {.or {.val {names(RUST_TRIPLE_CPU)}}}."
      ),
      class = "shinytauri_unsupported_target"
    )
  }
  paste(unname(RUST_TRIPLE_CPU[arch]), RUST_TRIPLE_OS[[platform]], sep = "-", recycle0 = TRUE)
}

#' Split a rustup toolchain name into its channel and host
#'
#' @param name Character string. A toolchain name such as
#'   `"1.100.1-aarch64-apple-darwin"`, `"stable-x86_64-pc-windows-msvc"` or a
#'   bare triple.
#' @return `list(channel, platform, arch)`, with `channel` `NULL` for a bare
#'   triple, or `NULL` when `name` does not end in one of the triples that
#'   [rust_target_triple()] returns.
#' @keywords internal
split_toolchain_name <- function(name) {
  pattern <- "^(?:(.+)-)?(aarch64|x86_64)-(apple-darwin|pc-windows-msvc|unknown-linux-gnu)$"
  parts <- regmatches(name, regexec(pattern, name, perl = TRUE))[[1]]
  if (length(parts) == 0) return(NULL)
  list(
    channel = if (nzchar(parts[[2]])) parts[[2]],
    platform = names(RUST_TRIPLE_OS)[match(parts[[4]], RUST_TRIPLE_OS)],
    arch = names(RUST_TRIPLE_CPU)[match(parts[[3]], RUST_TRIPLE_CPU)]
  )
}

#' Where shinytauri keeps its own Rust
#'
#' Builds the paths from `cache_dir(create = FALSE)`, so it creates nothing.
#'
#' @return `list(rustup_home, cargo_home, rustup)`: `<cache>/rust/rustup`,
#'   `<cache>/rust/cargo`, and `<cargo_home>/bin/rustup`, where rustup-init
#'   puts the cache's own rustup.
#' @keywords internal
rust_managed_home <- function() {
  root <- fs::path(cache_dir(create = FALSE), "rust")
  cargo_home <- fs::path(root, "cargo")
  list(
    rustup_home = fs::path(root, "rustup"),
    cargo_home = cargo_home,
    rustup = fs::path(cargo_home, "bin", exe_name("rustup"))
  )
}

#' Rust toolchains in the shinytauri cache for this machine
#'
#' @return Character vector. Names of the toolchains under
#'   `<rustup_home>/toolchains` that end in this machine's target triple and
#'   have a `cargo` executable.
#' @keywords internal
rust_managed_toolchains <- function() {
  dir <- fs::path(rust_managed_home()$rustup_home, "toolchains")
  if (!fs::dir_exists(dir)) return(character(0))
  toolchains <- basename(fs::dir_ls(dir))
  toolchains <- toolchains[endsWith(toolchains, paste0("-", rust_target_triple()))]
  toolchains[fs::file_exists(fs::path(dir, toolchains, "bin", exe_name("cargo")))]
}

#' Find a system rustup
#'
#' Looks on `PATH`, then in `<CARGO_HOME>/bin`, where `CARGO_HOME` defaults to
#' `.cargo` in the home directory (`USERPROFILE` on Windows, `HOME` elsewhere).
#'
#' @return Character string. The path to `rustup`, or `NULL`.
#' @keywords internal
find_system_rustup <- function() {
  on_path <- Sys.which("rustup")
  if (nzchar(on_path)) return(unname(on_path))

  cargo_home <- Sys.getenv("CARGO_HOME")
  if (!nzchar(cargo_home)) {
    home <- Sys.getenv(if (identical(detect_current_platform(), "win")) "USERPROFILE" else "HOME")
    cargo_home <- fs::path(home, ".cargo")
  }
  rustup <- fs::path(cargo_home, "bin", exe_name("rustup"))
  if (fs::file_exists(rustup)) as.character(rustup) else NULL
}

#' The default toolchain of a rustup
#'
#' rustup 1.29.3 names a default even when that toolchain is not installed, so
#' a name here does not mean it is installed.
#'
#' @param rustup Character string. Path to `rustup`.
#' @return Character string. The first word of `rustup default`, or `NULL`
#'   when it fails.
#' @keywords internal
rustup_default_toolchain <- function(rustup) {
  result <- run_command_safe(rustup, "default", env = c("current", RUSTUP_AUTO_INSTALL = "0"))
  if (result$status != 0) return(NULL)
  words <- strsplit(trimws(result$stdout), "\\s+")[[1]]
  if (length(words) == 0) NULL else words[[1]]
}

#' The bin directory of a toolchain that a rustup has installed
#'
#' Asks `rustup which cargo` with `RUSTUP_AUTO_INSTALL=0`, so a missing
#' toolchain is reported rather than downloaded.
#'
#' @param rustup Character string. Path to `rustup`.
#' @param toolchain Character string. A toolchain name such as `"1.100.1"` or
#'   `"stable-aarch64-apple-darwin"`.
#' @return Character string. The directory that holds the toolchain's `cargo`,
#'   or `NULL` when rustup does not have the toolchain.
#' @keywords internal
rustup_toolchain_bin <- function(rustup, toolchain) {
  result <- run_command_safe(rustup, c("which", "cargo", "--toolchain", toolchain),
                             env = c("current", RUSTUP_AUTO_INSTALL = "0"))
  if (result$status != 0) return(NULL)
  cargo <- trimws(result$stdout)
  if (!nzchar(cargo)) NULL else dirname(cargo)
}

#' Whether an executable is a rustup proxy
#'
#' Tells whether `path` is `rustup` under another name, without running either.
#'
#' @details
#' rustup answers as `cargo`, `rustc` and its other tools when called by their
#' names, so a `cargo` on `PATH` can be rustup itself in one of three forms:
#'
#' - a symbolic link to it, as Arch's and Debian's rustup packages install in
#'   `/usr/bin`;
#' - a hard link to it in its own directory, as rustup-init installs in
#'   `~/.cargo/bin`;
#' - a wrapper script in its own directory, as Homebrew's `rustup` installs.
#'
#' Reads only file metadata and the first two bytes of `path`.
#'
#' @param path Character string. Path to an executable such as `cargo`.
#' @param rustup Character string. Path to `rustup`.
#' @return `TRUE` when `path` is `rustup` in one of those forms, otherwise
#'   `FALSE`, including when either file does not exist.
#' @keywords internal
is_rustup_proxy <- function(path, rustup) {
  if (!all(fs::file_exists(c(path, rustup)))) return(FALSE)
  real <- as.character(fs::path_real(c(path, rustup)))
  if (real[[1]] == real[[2]]) return(TRUE)
  if (dirname(real[[1]]) != dirname(real[[2]])) return(FALSE)

  info <- fs::file_info(real)
  hard_link <- info$hard_links[[1]] > 1 && info$inode[[1]] > 0 &&
    info$device_id[[1]] == info$device_id[[2]] && info$inode[[1]] == info$inode[[2]]
  if (isTRUE(hard_link)) return(TRUE)

  start <- tryCatch(readBin(real[[1]], "raw", n = 2L), error = function(e) raw(0))
  identical(start, charToRaw("#!"))
}

#' Find the Rust toolchain to build with
#'
#' Looks in the shinytauri cache, then in a system rustup, then on `PATH`.
#'
#' @details
#' Takes the first of:
#'
#' 1. `<version or pin>-<host>` in the shinytauri cache.
#' 2. With `version` unset, the newest toolchain in the cache (numbered
#'    channels first, then others such as `stable`).
#' 3. With `version` set, that toolchain in a system rustup.
#' 4. With `version` set and a rustup in the cache, that toolchain, reported as
#'    not installed against the cache.
#' 5. With `version` set and a system rustup, that toolchain, reported as not
#'    installed against the system rustup.
#' 6. With `version` unset, the pin, or else the default toolchain, in a system
#'    rustup.
#' 7. `cargo` and `rustc` on `PATH`, unless that `cargo` is a proxy of the
#'    system rustup from step 6 (see [is_rustup_proxy()]).
#' 8. With `version` unset, a system rustup that has neither the pin nor its
#'    default, reported with its default (possibly `NULL`) as not installed.
#'
#' Steps 4 and 5 report a configured toolchain that is missing as not
#' installed, with the rustup that `install_rust(version = ...)` would use.
#' Step 7 skips the rustup's own proxies because step 6 has already found
#' their toolchain missing: running one would report nothing useful, and
#' rustup 1.28.1 and later would download the toolchain to run it.
#'
#' @param version Character string or `NULL`. The toolchain `rust.version`
#'   asks for; `NULL` accepts any Rust, preferring the pin.
#' @return `NULL` when no Rust is found. Otherwise
#'   `list(source, toolchain, bin_dir, rustup, rustup_home, cargo_home)`:
#'   `source` is `"managed"`, `"rustup"` or `"path"`; `toolchain` is `NULL`
#'   for `"path"` and for a rustup with no default; `bin_dir` is `NULL` when
#'   the rustup lacks the toolchain; `rustup_home` and `cargo_home` are set
#'   only for `"managed"`.
#' @keywords internal
rust_toolchain <- function(version = NULL) {
  host <- rust_target_triple()
  home <- rust_managed_home()
  pin <- SHINYTAURI_DEFAULTS$runtime_versions$rust

  from_cache <- function(toolchain, installed = TRUE) {
    list(
      source = "managed",
      toolchain = toolchain,
      bin_dir = if (installed) fs::path(home$rustup_home, "toolchains", toolchain, "bin"),
      rustup = home$rustup,
      rustup_home = home$rustup_home,
      cargo_home = home$cargo_home
    )
  }
  from_system <- function(source, toolchain, bin_dir, rustup = NULL) {
    list(source = source, toolchain = toolchain, bin_dir = bin_dir, rustup = rustup,
         rustup_home = NULL, cargo_home = NULL)
  }

  # 1. The requested toolchain, or else the pin, in the cache
  cached <- rust_managed_toolchains()
  wanted <- paste0(version %||% pin, "-", host)
  if (wanted %in% cached) return(from_cache(wanted))

  # 2. Unset: the newest toolchain in the cache
  if (is.null(version) && length(cached) > 0) {
    channels <- vapply(cached, function(name) split_toolchain_name(name)$channel %||% "", character(1))
    newest <- order(numeric_version(channels, strict = FALSE), decreasing = TRUE, na.last = TRUE)[[1]]
    return(from_cache(cached[[newest]]))
  }

  rustup <- find_system_rustup()
  default <- NULL
  if (!is.null(version)) {
    # 3. The requested toolchain in the system rustup
    bin_dir <- if (!is.null(rustup)) rustup_toolchain_bin(rustup, version)
    if (!is.null(bin_dir)) return(from_system("rustup", version, bin_dir, rustup))
    # 4. Missing, against the cache's rustup
    if (fs::file_exists(home$rustup)) return(from_cache(wanted, installed = FALSE))
    # 5. Missing, against the system rustup
    if (!is.null(rustup)) return(from_system("rustup", version, NULL, rustup))
  } else if (!is.null(rustup)) {
    # 6. Unset: the pin, or else rustup's default, in the system rustup
    bin_dir <- rustup_toolchain_bin(rustup, pin)
    if (!is.null(bin_dir)) return(from_system("rustup", pin, bin_dir, rustup))
    default <- rustup_default_toolchain(rustup)
    bin_dir <- if (!is.null(default)) rustup_toolchain_bin(rustup, default)
    if (!is.null(bin_dir)) return(from_system("rustup", default, bin_dir, rustup))
  }

  # 7. cargo and rustc on PATH, unless that cargo is the rustup from step 6
  cargo <- unname(Sys.which("cargo"))
  if (nzchar(cargo) && nzchar(Sys.which("rustc")) &&
      (is.null(rustup) || !is_rustup_proxy(cargo, rustup))) {
    return(from_system("path", NULL, dirname(cargo)))
  }

  # 8. Unset: the system rustup, which has neither the pin nor its default
  if (!is.null(rustup)) return(from_system("rustup", default, NULL, rustup))

  NULL
}

#' The first version number in a tool's output
#'
#' @param x Character vector, such as the output of `rustc --version`.
#' @return Character string. The first `x.y.z` in `x`, such as `"1.100.1"`
#'   from `"rustc 1.100.1 (20ddd0171 2026-11-25)"`, or `NULL` when there is
#'   none.
#' @keywords internal
parse_semver <- function(x) {
  found <- regmatches(x, regexpr("[0-9]+\\.[0-9]+\\.[0-9]+", x))
  if (length(found) == 0) NULL else found[[1]]
}

#' Find a tool in a Rust toolchain
#'
#' @param name Character string. The tool's name without an extension, such as
#'   `"cargo"`.
#' @param rust A toolchain from [rust_toolchain()], or `NULL`.
#' @return The path `<bin_dir>/<name>` (with `.exe` on Windows) when that file
#'   exists, otherwise `NULL`. Also `NULL` when `rust` or its `bin_dir` is
#'   `NULL`.
#' @keywords internal
rust_executable <- function(name, rust = rust_toolchain()) {
  if (is.null(rust) || is.null(rust$bin_dir)) return(NULL)
  path <- fs::path(rust$bin_dir, exe_name(name))
  if (fs::file_exists(path)) path else NULL
}

#' Targets whose standard library a Rust sysroot has
#'
#' @param sysroot Character string. The output of `rustc --print sysroot`.
#' @return Character vector. The sorted names of the directories under
#'   `<sysroot>/lib/rustlib` that contain a `lib` directory, such as
#'   `"aarch64-apple-darwin"`. Folders such as `etc` and `src` have none.
#' @keywords internal
rust_installed_targets <- function(sysroot) {
  rustlib <- fs::path(sysroot, "lib", "rustlib")
  if (!fs::dir_exists(rustlib)) return(character(0))
  dirs <- fs::dir_ls(rustlib, type = "directory")
  sort(basename(dirs[fs::dir_exists(fs::path(dirs, "lib"))]))
}

#' Ask a Rust toolchain for its versions and installed targets
#'
#' Runs `rustc` and `cargo` from the toolchain's `bin_dir` directly, never from
#' `PATH`, in the environment from [rust_subprocess_env()], which turns off
#' rustup's auto-install: a rustup proxy whose toolchain is missing fails
#' instead of downloading it. Starts no process when `bin_dir` is `NULL`.
#'
#' @param rust A toolchain from [rust_toolchain()].
#' @return `list(rustc, cargo, targets)`: `rustc` and `cargo` are the versions
#'   from `--version`, or `NULL` when the tool fails or prints none; `targets`
#'   is [rust_installed_targets()] of `rustc --print sysroot`, or
#'   `character(0)` when that fails.
#' @keywords internal
rust_toolchain_probe <- function(rust) {
  if (is.null(rust) || is.null(rust$bin_dir)) {
    return(list(rustc = NULL, cargo = NULL, targets = character(0)))
  }
  env <- rust_subprocess_env(rust)
  run <- function(tool, args) {
    run_command_safe(fs::path(rust$bin_dir, exe_name(tool)), args, env = env)
  }
  version <- function(tool) {
    result <- run(tool, "--version")
    if (result$status != 0) NULL else parse_semver(result$stdout)
  }

  printed <- run("rustc", c("--print", "sysroot"))
  sysroot <- if (printed$status == 0) trimws(printed$stdout) else ""
  list(
    rustc = version("rustc"),
    cargo = version("cargo"),
    targets = if (nzchar(sysroot)) rust_installed_targets(sysroot) else character(0)
  )
}

#' Put a directory first on a search path
#'
#' @param dir Character string. The directory to put first.
#' @param path Character string. A search path separated by
#'   `.Platform$path.sep`.
#' @return Character string. `dir`, then every other non-empty entry of `path`
#'   in order, with any other copy of `dir` removed. Entries are compared after
#'   [fs::path_tidy()], so `"/tc/bin/"` is a copy of `"/tc/bin"`.
#' @keywords internal
path_with_first <- function(dir, path = Sys.getenv("PATH")) {
  dir <- as.character(dir)
  entries <- strsplit(path, .Platform$path.sep, fixed = TRUE)[[1]]
  entries <- entries[nzchar(entries) & fs::path_tidy(entries) != fs::path_tidy(dir)]
  paste(c(dir, entries), collapse = .Platform$path.sep)
}

#' The environment to run a Rust toolchain's tools in
#'
#' Makes the toolchain's tools, and the tools they start, run from that
#' toolchain: its `bin_dir` goes first on `PATH`, so an earlier `cargo` or
#' `rustc` on `PATH`, such as Homebrew's, cannot shadow it.
#'
#' @details
#' After `"current"`, which keeps the rest of the session's environment, sets:
#'
#' 1. `RUSTUP_HOME` and `CARGO_HOME`, for a toolchain in the shinytauri cache;
#' 2. `RUSTUP_TOOLCHAIN`, for a toolchain that rustup manages, so a rustup
#'    proxy runs that toolchain; then `RUSTUP_AUTO_INSTALL = "0"` for every
#'    toolchain, so a rustup proxy whose toolchain is missing fails rather
#'    than downloading it. A Rust found on `PATH` gets it too: its `cargo` may
#'    be a proxy of a rustup that [rust_toolchain()] cannot see, and a `cargo`
#'    that is not a rustup proxy ignores it;
#' 3. `PATH`, with `bin_dir` first (see [path_with_first()]);
#' 4. `DYLD_FALLBACK_LIBRARY_PATH` on macOS, with the toolchain's `lib` first
#'    when it holds `libLLVM.dylib`. rustup's `rust-objcopy`, which removes
#'    the symbols from a release build, does not find that library itself,
#'    and the build then keeps them with only a warning;
#' 5. `CARGO_TARGET_DIR`, when `target_dir` is given.
#'
#' Callers add their own variables with `c(env, KEY = value)`.
#'
#' @param rust A toolchain from [rust_toolchain()], or `NULL`.
#' @param target_dir Character string or `NULL`. The directory for cargo's
#'   build output, such as [cargo_target_dir()].
#' @return A named character vector for the `env` argument of
#'   [run_command_safe()], or `NULL` when `rust` or its `bin_dir` is `NULL`.
#' @keywords internal
rust_subprocess_env <- function(rust = rust_toolchain(), target_dir = NULL) {
  if (is.null(rust) || is.null(rust$bin_dir)) return(NULL)

  env <- "current"
  if (identical(rust$source, "managed")) {
    env <- c(env, RUSTUP_HOME = as.character(rust$rustup_home),
             CARGO_HOME = as.character(rust$cargo_home))
  }
  if (!is.null(rust$toolchain)) env <- c(env, RUSTUP_TOOLCHAIN = as.character(rust$toolchain))
  env <- c(env, RUSTUP_AUTO_INSTALL = "0", PATH = path_with_first(rust$bin_dir))
  lib_dir <- fs::path(fs::path_dir(rust$bin_dir), "lib")
  if (identical(detect_current_platform(), "mac") &&
      fs::file_exists(fs::path(lib_dir, "libLLVM.dylib"))) {
    # Setting the variable replaces macOS's own list, so keep that.
    fallback <- Sys.getenv("DYLD_FALLBACK_LIBRARY_PATH", "/usr/local/lib:/usr/lib")
    env <- c(env, DYLD_FALLBACK_LIBRARY_PATH = path_with_first(lib_dir, fallback))
  }
  if (!is.null(target_dir)) env <- c(env, CARGO_TARGET_DIR = as.character(target_dir))
  env
}

#' Where cargo builds the apps for one Tauri version and target
#'
#' Apps built with the same Tauri version and target share this directory, so
#' Tauri's dependencies compile once rather than once per app. Builds the path
#' and creates nothing. The last folder is named `target`, as the wrapper
#' needs: only a binary run from a cargo output folder takes its resources
#' from `SHINYTAURI_RESOURCES`, which is how [run_tauri_app()] runs an app
#' without bundling it.
#'
#' On Windows the folder is outside the cache, in [windows_target_root()],
#' and has no `<triple>` level: cargo already keeps each target's output in
#' `target/<triple>`. The build's paths are then far shorter, which matters
#' when Windows' long paths are off and every path must stay under 260
#' characters.
#'
#' @param tauri_version Character string. The Tauri version, such as
#'   `"2.13.0"`.
#' @param triple Character string. The Rust target triple, such as
#'   `"aarch64-apple-darwin"`.
#' @return The path `<cache>/cargo-target/<tauri_version>/<triple>/target`,
#'   whose parent, the `<triple>` folder, [cache_remove()] deletes. On
#'   Windows, `%LOCALAPPDATA%/shinytauri/ct/<tauri_version>/target`, where
#'   [cache_remove()] deletes `target/<triple>`.
#' @keywords internal
cargo_target_dir <- function(tauri_version, triple) {
  root <- windows_target_root()
  if (!is.null(root)) return(fs::path(root, tauri_version, "target"))
  fs::path(cache_dir(create = FALSE), "cargo-target", tauri_version, triple, "target")
}

#' Where the Windows build caches are
#'
#' `%LOCALAPPDATA%/shinytauri/ct`, beside the folder that holds the cache
#' rather than inside it, so cargo's paths stay short.
#' [cargo_target_dir()], [cache_info()], [cache_remove()] and [cache_clear()]
#' all read it from here.
#'
#' @return The path on Windows, or `NULL` elsewhere and when `LOCALAPPDATA`
#'   is not set; the build cache is then inside the cache.
#' @keywords internal
windows_target_root <- function() {
  local <- Sys.getenv("LOCALAPPDATA")
  if (!nzchar(local) || detect_current_platform() != "win") return(NULL)
  fs::path(local, "shinytauri", "ct")
}
