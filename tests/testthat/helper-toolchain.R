# Pretend to run on `platform`/`arch`.
local_host <- function(platform = "mac", arch = "arm64", env = parent.frame()) {
  testthat::local_mocked_bindings(
    detect_current_platform = function() platform,
    detect_current_arch = function() arch,
    .env = env
  )
}

# Point cache_dir() at an empty temporary directory and return it. LOCALAPPDATA,
# which holds the Windows build cache, points at another, so no test
# reaches the user's own.
local_cache_root <- function(env = parent.frame()) {
  root <- withr::local_tempdir(.local_envir = env)
  withr::local_envvar(LOCALAPPDATA = withr::local_tempdir(.local_envir = env), .local_envir = env)
  testthat::local_mocked_bindings(cache_dir = function(create = TRUE) root, .env = env)
  root
}

# An executable stub that Sys.which() finds on this OS.
fake_exe <- function(dir, name) {
  path <- file.path(dir, if (.Platform$OS.type == "windows") paste0(name, ".exe") else name)
  writeLines("#!/bin/sh\n", path)
  Sys.chmod(path, "0755")
  path
}

# An executable that, unlike fake_exe(), is not a script: a compiled cargo or
# rustup.
fake_binary <- function(dir, name) {
  path <- file.path(dir, if (.Platform$OS.type == "windows") paste0(name, ".exe") else name)
  writeBin(as.raw(c(0x7f, 0x45, 0x4c, 0x46)), path)
  Sys.chmod(path, "0755")
  path
}

# A toolchain as rustup lays it out under <root>/rust/rustup/toolchains/<name>,
# with the standard library installed for `targets`.
fake_toolchain <- function(root, name, targets = sub("^[^-]+-", "", name)) {
  dir <- file.path(root, "rust", "rustup", "toolchains", name)
  dir.create(file.path(dir, "bin"), recursive = TRUE, showWarnings = FALSE)
  for (tool in c("cargo", "rustc")) file.create(file.path(dir, "bin", exe_name(tool)))
  for (target in targets) {
    dir.create(file.path(dir, "lib", "rustlib", target, "lib"), recursive = TRUE, showWarnings = FALSE)
  }
  invisible(dir)
}

# normalizePath() leaves a path that does not exist as it is, so tidy it too:
# fs::path() writes macOS's "T//Rtmp..." temp dir as "T/Rtmp...".
expect_same_path <- function(actual, expected) {
  same <- function(path) as.character(fs::path_tidy(normalizePath(as.character(path), mustWork = FALSE)))
  testthat::expect_equal(same(actual), same(expected))
}

# The SHA-256 of a file holding `text`, written with writeLines() as fake downloads are.
sha256_of_lines <- function(text) {
  path <- tempfile()
  on.exit(unlink(path))
  writeLines(text, path)
  unname(tools::sha256sum(path))
}

# Pretend the toolchain is in a given state. `source = NULL` means no Rust;
# `installed = FALSE` means rustup lacks the toolchain; `cli = NULL` means no Tauri CLI.
local_fake_toolchain <- function(rustc = "1.100.1", source = "managed",
                                 toolchain = "1.100.1-aarch64-apple-darwin",
                                 targets = "aarch64-apple-darwin", installed = TRUE,
                                 cli = "2.13.0", env = parent.frame()) {
  rust <- if (!is.null(source)) list(
    source = source,
    toolchain = if (source == "path") NULL else toolchain,
    bin_dir = if (installed) "/fake/bin" else NULL,
    rustup = if (source == "path") NULL else "/fake/rustup",
    rustup_home = NULL, cargo_home = NULL
  )
  testthat::local_mocked_bindings(
    rust_toolchain = function(version = NULL) rust,
    rust_toolchain_probe = function(rust) list(rustc = rustc, cargo = rustc, targets = targets),
    rust_managed_toolchains = function() character(0),
    tauri_cli_executable = function(version = NULL) if (!is.null(cli)) "/fake/cargo-tauri",
    tauri_cli_version = function(path) cli,
    tauri_cli_list_installed = function() character(0),
    .env = env
  )
}

# Report a working toolchain, for tests about something else.
local_tauri_toolchain_ok <- function(env = parent.frame()) {
  testthat::local_mocked_bindings(
    validate_rust_toolchain = function(...) invisible(list(
      source = "managed", toolchain = "1.100.1-aarch64-apple-darwin", version = "1.100.1",
      cargo_version = "1.100.1", targets = "aarch64-apple-darwin", bin_dir = "/fake/bin")),
    validate_tauri_cli = function(...) invisible(list(path = "/fake/cargo-tauri", version = "2.13.0")),
    validate_platform_build_tools = function(...) invisible(list(platform = "mac", tool = "Xcode Command Line Tools")),
    .env = env
  )
}

# Report a working Python with shinylive, for tests about something else, so
# that they do not start this machine's Python.
local_python_ok <- function(env = parent.frame()) {
  testthat::local_mocked_bindings(
    validate_python_available = function() invisible("python3"),
    validate_python_shinylive_installed = function() invisible("0.10.12"),
    .env = env
  )
}
