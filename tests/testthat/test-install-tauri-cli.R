test_that("tauri_cli_download_url uses zip on macOS and Windows and tgz on Linux", {
  base <- "https://github.com/tauri-apps/tauri/releases/download/tauri-cli-v2.13.0/cargo-tauri-"
  expect_equal(tauri_cli_download_url("2.13.0", "aarch64-apple-darwin"), paste0(base, "aarch64-apple-darwin.zip"))
  expect_equal(tauri_cli_download_url("2.13.0", "aarch64-pc-windows-msvc"), paste0(base, "aarch64-pc-windows-msvc.zip"))
  expect_equal(tauri_cli_download_url("2.13.0", "x86_64-unknown-linux-gnu"), paste0(base, "x86_64-unknown-linux-gnu.tgz"))
})

test_that("the pinned CLI is checked against the pinned hash, without a request", {
  local_mocked_bindings(tauri_cli_published_sha256 = function(...) stop("must not be called"))
  expect_equal(tauri_cli_expected_sha256("2.13.0", "x86_64-unknown-linux-gnu"),
               "b1c20ce3911604d27a61b7c7db67bf621e316c6e9d75f52c4b77d78c7069d42a")
})

test_that("another CLI version is checked against GitHub's digest", {
  local_mocked_bindings(tauri_cli_published_sha256 = function(version, asset) {
    expect_equal(asset, "cargo-tauri-aarch64-apple-darwin.zip")
    strrep("a", 64)
  })
  expect_equal(tauri_cli_expected_sha256("2.12.6", "aarch64-apple-darwin"), strrep("a", 64))
})

test_that("tauri_cli_published_sha256 reads an asset's digest, and is NULL without one", {
  mockery::stub(tauri_cli_published_sha256, "jsonlite::fromJSON", function(...) {
    list(assets = data.frame(name = c("cargo-tauri-aarch64-apple-darwin.zip", "old.tgz"),
                             digest = c(paste0("sha256:", strrep("b", 64)), NA)))
  })
  expect_equal(tauri_cli_published_sha256("2.13.0", "cargo-tauri-aarch64-apple-darwin.zip"), strrep("b", 64))
  expect_null(tauri_cli_published_sha256("2.13.0", "old.tgz"))
  mockery::stub(tauri_cli_published_sha256, "jsonlite::fromJSON", function(...) stop("HTTP error 404"))
  expect_null(tauri_cli_published_sha256("2.0.0", "old.tgz"))
})

# An install path for version 2.13.0 in a fresh temporary directory, removed with the calling test.
cli_install_path <- function() file.path(withr::local_tempdir(.local_envir = parent.frame()), "2.13.0")

test_that("download_tauri_cli_binary checks, extracts and makes cargo-tauri executable", {
  local_host("mac", "arm64")
  install_path <- cli_install_path()
  mockery::stub(download_tauri_cli_binary, "utils::download.file", function(url, destfile, ...) {
    writeLines("fake zip", destfile)
    0L
  })
  local_mocked_bindings(tauri_cli_expected_sha256 = function(version, triple) sha256_of_lines("fake zip"))
  mockery::stub(download_tauri_cli_binary, "utils::unzip", function(zipfile, exdir, ...) {
    writeLines("binary", file.path(exdir, "cargo-tauri"))
    Sys.chmod(file.path(exdir, "cargo-tauri"), "644")
  })
  local_mocked_bindings(tauri_cli_version = function(path) "2.13.0")

  exe <- download_tauri_cli_binary("2.13.0", "aarch64-apple-darwin", install_path, verbose = FALSE)
  expect_same_path(exe, file.path(install_path, "cargo-tauri"))
  skip_on_os("windows")
  expect_equal(unname(file.access(exe, 1)), 0L)
})

test_that("download_tauri_cli_binary unpacks a Linux .tgz with the system tar", {
  local_host("linux", "x64")
  install_path <- cli_install_path()
  seen <- mockery::mock()
  mockery::stub(download_tauri_cli_binary, "utils::download.file", function(url, destfile, ...) {
    writeLines("fake tgz", destfile)
    0L
  })
  local_mocked_bindings(tauri_cli_expected_sha256 = function(version, triple) sha256_of_lines("fake tgz"))
  mockery::stub(download_tauri_cli_binary, "utils::untar", function(tarfile, exdir, tar, ...) {
    seen(ext = tools::file_ext(tarfile), tar = tar)
    writeLines("binary", file.path(exdir, "cargo-tauri"))
  })
  local_mocked_bindings(tauri_cli_version = function(path) "2.13.0")

  download_tauri_cli_binary("2.13.0", "x86_64-unknown-linux-gnu", install_path, verbose = FALSE)
  expect_equal(mockery::mock_args(seen)[[1]], list(ext = "tgz", tar = extract_tar_program()))
})

test_that("a forced reinstall from an archive without cargo-tauri keeps the working CLI", {
  local_host("mac", "arm64")
  install_path <- cli_install_path()
  dir.create(install_path, recursive = TRUE)
  writeLines("old", file.path(install_path, "cargo-tauri"))
  mockery::stub(download_tauri_cli_binary, "utils::download.file", function(url, destfile, ...) {
    writeLines("fake zip", destfile)
    0L
  })
  local_mocked_bindings(tauri_cli_expected_sha256 = function(version, triple) sha256_of_lines("fake zip"))
  mockery::stub(download_tauri_cli_binary, "utils::unzip", function(zipfile, exdir, ...) {
    writeLines("readme", file.path(exdir, "README.md"))
  })

  expect_error(download_tauri_cli_binary("2.13.0", "aarch64-apple-darwin", install_path, verbose = FALSE),
               class = "shinytauri_tauri_cli_broken")
  expect_equal(readLines(file.path(install_path, "cargo-tauri")), "old")
  expect_equal(list.files(dirname(install_path)), "2.13.0")
})

test_that("a forced reinstall whose archive fails to extract keeps the working CLI", {
  local_host("mac", "arm64")
  install_path <- cli_install_path()
  dir.create(install_path, recursive = TRUE)
  writeLines("old", file.path(install_path, "cargo-tauri"))
  mockery::stub(download_tauri_cli_binary, "utils::download.file", function(url, destfile, ...) {
    writeLines("fake zip", destfile)
    0L
  })
  local_mocked_bindings(tauri_cli_expected_sha256 = function(version, triple) sha256_of_lines("fake zip"))
  mockery::stub(download_tauri_cli_binary, "utils::unzip", function(...) stop("zip file is corrupt"))

  expect_error(download_tauri_cli_binary("2.13.0", "aarch64-apple-darwin", install_path, verbose = FALSE),
               "corrupt", class = "shinytauri_tauri_cli_broken")
  expect_equal(readLines(file.path(install_path, "cargo-tauri")), "old")
  expect_equal(list.files(dirname(install_path)), "2.13.0")
})

test_that("a warning while unpacking is a broken CLI", {
  install_path <- cli_install_path()
  dir.create(install_path, recursive = TRUE)
  writeLines("old", file.path(install_path, "cargo-tauri"))
  mockery::stub(download_tauri_cli_binary, "utils::download.file", function(url, destfile, ...) {
    writeLines("fake archive", destfile)
    0L
  })
  local_mocked_bindings(tauri_cli_expected_sha256 = function(version, triple) sha256_of_lines("fake archive"))
  # A truncated archive warns, and leaves whatever it could unpack.
  truncated <- function(exdir) {
    writeLines("half a binary", file.path(exdir, "cargo-tauri"))
    warning("truncated")
  }
  mockery::stub(download_tauri_cli_binary, "utils::unzip", function(zipfile, exdir, ...) truncated(exdir))
  mockery::stub(download_tauri_cli_binary, "utils::untar", function(tarfile, exdir, ...) truncated(exdir))
  local_mocked_bindings(tauri_cli_version = function(path) stop("must not run a half-unpacked CLI"))

  for (triple in c("aarch64-apple-darwin", "x86_64-unknown-linux-gnu")) {
    cnd <- expect_error(download_tauri_cli_binary("2.12.6", triple, install_path, verbose = FALSE),
                        "truncated", class = "shinytauri_tauri_cli_broken")
    expect_equal(cnd$body[["x"]], "truncated")
    expect_match(cnd$body[["i"]], 'install_tauri_cli(version = "2.12.6", method = "cargo")', fixed = TRUE)
    expect_equal(readLines(file.path(install_path, "cargo-tauri")), "old")
    expect_equal(list.files(dirname(install_path)), "2.13.0")
  }
})

test_that("a failed download has its class", {
  install_path <- cli_install_path()
  local_mocked_bindings(tauri_cli_expected_sha256 = function(version, triple) strrep("a", 64))
  mockery::stub(download_tauri_cli_binary, "utils::download.file", function(...) stop("HTTP 503"))
  expect_error(download_tauri_cli_binary("2.13.0", "aarch64-apple-darwin", install_path, verbose = FALSE),
               "HTTP 503", class = "shinytauri_download_failed")

  mockery::stub(download_tauri_cli_binary, "utils::download.file", function(...) 1L)
  expect_error(download_tauri_cli_binary("2.13.0", "aarch64-apple-darwin", install_path, verbose = FALSE),
               "returned status 1", class = "shinytauri_download_failed")
  expect_false(dir.exists(install_path))
})

test_that("a CLI folder that survives unlink() stops the install", {
  local_host("mac", "arm64")
  install_path <- cli_install_path()
  dir.create(install_path, recursive = TRUE)
  writeLines("old", file.path(install_path, "cargo-tauri"))
  staging <- withr::local_tempdir()
  writeLines("new", file.path(staging, "cargo-tauri"))
  local_mocked_bindings(tauri_cli_version = function(path) "2.12.6")
  # On Windows, unlink() cannot remove a cargo-tauri.exe that is running.
  mockery::stub(install_staged_tauri_cli, "unlink", function(...) 0L)

  cnd <- expect_error(install_staged_tauri_cli(staging, "2.12.6", install_path),
                      class = "shinytauri_tauri_cli_in_use")
  expect_match(cnd$body[["i"]], "Close any program that is running", fixed = TRUE)
  expect_match(cnd$body[["i"]], 'shinytauri::install_tauri_cli("2.12.6", force = TRUE)', fixed = TRUE)
  expect_equal(readLines(file.path(install_path, "cargo-tauri")), "old")
  expect_equal(readLines(file.path(staging, "cargo-tauri")), "new")
})

test_that("the cargo hints and the missing-exe abort name the version", {
  local_host("mac", "arm64")
  install_path <- cli_install_path()
  staging <- withr::local_tempdir()

  cnd <- expect_error(install_staged_tauri_cli(staging, "2.12.6", install_path),
                      class = "shinytauri_tauri_cli_broken")
  expect_match(cnd$body[["i"]], 'shinytauri::install_tauri_cli("2.12.6", force = TRUE)', fixed = TRUE)
  expect_match(cnd$body[["i"]], 'method = "cargo"', fixed = TRUE)

  writeLines("binary", file.path(staging, "cargo-tauri"))
  local_mocked_bindings(tauri_cli_version = function(path) NULL)
  cnd <- expect_error(install_staged_tauri_cli(staging, "2.12.6", install_path),
                      "does not run", class = "shinytauri_tauri_cli_broken")
  expect_match(cnd$body[["i"]], 'install_tauri_cli(version = "2.12.6", method = "cargo")', fixed = TRUE)

  local_mocked_bindings(tauri_cli_expected_sha256 = function(version, triple) NULL)
  cnd <- expect_error(download_tauri_cli_binary("2.12.6", "aarch64-apple-darwin", install_path, verbose = FALSE),
                      class = "shinytauri_checksum_unavailable")
  expect_match(cnd$body[["i"]], 'install_tauri_cli(version = "2.12.6", method = "cargo")', fixed = TRUE)
})

test_that("a checksum mismatch stops the install, and a missing checksum stops it before downloading", {
  local_host("mac", "arm64")
  install_path <- cli_install_path()
  mockery::stub(download_tauri_cli_binary, "utils::download.file", function(url, destfile, ...) {
    writeLines("fake zip", destfile)
    0L
  })
  mockery::stub(download_tauri_cli_binary, "utils::unzip", function(zipfile, exdir, ...) {
    writeLines("binary", file.path(exdir, "cargo-tauri"))
  })
  local_mocked_bindings(tauri_cli_version = function(path) "2.13.0")

  local_mocked_bindings(tauri_cli_expected_sha256 = function(version, triple) strrep("0", 64))
  expect_error(download_tauri_cli_binary("2.13.0", "aarch64-apple-darwin", install_path, verbose = FALSE),
               class = "shinytauri_checksum_mismatch")
  expect_false(dir.exists(install_path))

  local_mocked_bindings(tauri_cli_expected_sha256 = function(version, triple) NULL)
  mockery::stub(download_tauri_cli_binary, "utils::download.file", function(...) stop("must not download"))
  expect_error(download_tauri_cli_binary("2.0.0", "aarch64-apple-darwin", install_path, verbose = FALSE),
               class = "shinytauri_checksum_unavailable")
  expect_false(dir.exists(install_path))
})

test_that("a CLI that does not run is reported as broken and not installed", {
  local_host("linux", "x64")
  install_path <- cli_install_path()
  mockery::stub(download_tauri_cli_binary, "utils::download.file", function(url, destfile, ...) {
    writeLines("fake tgz", destfile)
    0L
  })
  local_mocked_bindings(tauri_cli_expected_sha256 = function(version, triple) sha256_of_lines("fake tgz"))
  mockery::stub(download_tauri_cli_binary, "utils::untar", function(tarfile, exdir, ...) {
    writeLines("binary", file.path(exdir, "cargo-tauri"))
  })
  local_mocked_bindings(tauri_cli_version = function(path) NULL)

  expect_error(download_tauri_cli_binary("2.13.0", "x86_64-unknown-linux-gnu", install_path, verbose = FALSE),
               class = "shinytauri_tauri_cli_broken")
  expect_false(dir.exists(install_path))
})

test_that("install_tauri_cli returns the cached CLI without downloading", {
  local_host("mac", "arm64")
  root <- local_cache_root()
  dir <- file.path(root, "tauri-cli", "mac", "arm64", "2.13.0")
  dir.create(dir, recursive = TRUE)
  file.create(file.path(dir, "cargo-tauri"))
  local_mocked_bindings(download_tauri_cli_binary = function(...) stop("must not download"))
  expect_same_path(install_tauri_cli(verbose = FALSE), file.path(dir, "cargo-tauri"))
})

test_that("auto falls back to cargo when the prebuilt CLI does not run, cannot be downloaded or cannot be checked", {
  local_host("linux", "x64")
  root <- local_cache_root()
  built <- mockery::mock(file.path(root, "built", "cargo-tauri"), cycle = TRUE)
  local_mocked_bindings(
    download_tauri_cli_binary = function(...) cli::cli_abort("does not run", class = "shinytauri_tauri_cli_broken"),
    build_tauri_cli_with_cargo = built
  )
  expect_same_path(install_tauri_cli(verbose = FALSE), file.path(root, "built", "cargo-tauri"))
  local_mocked_bindings(
    download_tauri_cli_binary = function(...) cli::cli_abort("404", class = "shinytauri_download_failed")
  )
  install_tauri_cli(version = "2.12.6", verbose = FALSE)
  local_mocked_bindings(
    download_tauri_cli_binary = function(...) cli::cli_abort("no hash", class = "shinytauri_checksum_unavailable")
  )
  install_tauri_cli(version = "2.0.0", verbose = FALSE)
  mockery::expect_called(built, 3)
  expect_equal(mockery::mock_args(built)[[2]][[1]], "2.12.6")
  expect_equal(mockery::mock_args(built)[[3]][[1]], "2.0.0")
})

test_that("auto never falls back after a checksum mismatch, and 'binary' never falls back", {
  local_host("linux", "x64")
  local_cache_root()
  local_mocked_bindings(
    download_tauri_cli_binary = function(...) cli::cli_abort("bad", class = "shinytauri_checksum_mismatch"),
    build_tauri_cli_with_cargo = function(...) stop("must not build")
  )
  expect_error(install_tauri_cli(verbose = FALSE), class = "shinytauri_checksum_mismatch")
  local_mocked_bindings(
    download_tauri_cli_binary = function(...) cli::cli_abort("does not run", class = "shinytauri_tauri_cli_broken")
  )
  expect_error(install_tauri_cli(method = "binary", verbose = FALSE), class = "shinytauri_tauri_cli_broken")
})

test_that("auto says why it builds from source", {
  local_host("linux", "x64")
  local_cache_root()
  local_mocked_bindings(
    download_tauri_cli_binary = function(...) cli::cli_abort("HTTP 503", class = "shinytauri_download_failed"),
    build_tauri_cli_with_cargo = function(...) "/fake/cargo-tauri"
  )
  messages <- capture_messages(install_tauri_cli(force = TRUE))
  expect_match(messages, "The prebuilt Tauri CLI is not usable here (HTTP 503); building it with cargo",
               fixed = TRUE, all = FALSE)
})

test_that("install_tauri_cli refuses a CLI that is not Tauri 2", {
  expect_error(install_tauri_cli("1.6.3", verbose = FALSE), class = "shinytauri_tauri_major_unsupported")
})

test_that("build_tauri_cli_with_cargo installs the exact version, locked, with the toolchain's environment", {
  local_host("linux", "x64")
  bin <- withr::local_tempdir()
  cargo <- file.path(bin, exe_name("cargo"))
  file.create(cargo)
  install_path <- cli_install_path()
  calls <- mockery::mock()
  local_mocked_bindings(
    rust_toolchain = function(version = NULL) list(source = "rustup", toolchain = "stable", bin_dir = bin),
    tauri_cli_version = function(path) "2.13.0",
    run_toolchain_install = function(command, args, env = NULL, verbose = TRUE) {
      calls(command = command, args = args, env = env)
      root <- args[which(args == "--root") + 1]
      dir.create(file.path(root, "bin"), recursive = TRUE)
      writeLines("binary", file.path(root, "bin", "cargo-tauri"))
      list(status = 0L, stdout = "", stderr = "")
    }
  )

  exe <- build_tauri_cli_with_cargo("2.13.0", install_path, verbose = FALSE)

  call <- mockery::mock_args(calls)[[1]]
  expect_same_path(call$command, cargo)
  expect_equal(call$args[1:6], c("install", "tauri-cli", "--version", "=2.13.0", "--locked", "--root"))
  expect_equal(call$env[["RUSTUP_TOOLCHAIN"]], "stable")
  expect_same_path(exe, file.path(install_path, "bin", "cargo-tauri"))
})

test_that("the cargo build says about 525 crates", {
  local_host("linux", "x64")
  bin <- withr::local_tempdir()
  file.create(file.path(bin, exe_name("cargo")))
  local_mocked_bindings(
    rust_toolchain = function(version = NULL) list(source = "rustup", toolchain = "stable", bin_dir = bin),
    tauri_cli_version = function(path) "2.13.0",
    run_toolchain_install = function(command, args, env = NULL, verbose = TRUE) {
      root <- args[which(args == "--root") + 1]
      writeLines("binary", file.path(root, exe_name("cargo-tauri")))
      list(status = 0L, stdout = "", stderr = "")
    }
  )
  messages <- capture_messages(build_tauri_cli_with_cargo("2.13.0", cli_install_path(), verbose = TRUE))
  expect_match(messages, "about 525 crates", fixed = TRUE, all = FALSE)
})

test_that("building the CLI from source needs Rust", {
  local_mocked_bindings(rust_toolchain = function(version = NULL) NULL)
  expect_error(build_tauri_cli_with_cargo("2.13.0", tempfile(), verbose = FALSE),
               class = "shinytauri_rust_not_found")
})

test_that("tauri_cli_executable prefers the pinned CLI, then the newest cached 2.x, then PATH", {
  local_host("mac", "arm64")
  root <- local_cache_root()
  add_cli <- function(version, sub = ".") {
    dir <- file.path(root, "tauri-cli", "mac", "arm64", version, sub)
    dir.create(dir, recursive = TRUE, showWarnings = FALSE)
    file.create(file.path(dir, "cargo-tauri"))
  }
  path_dir <- withr::local_tempdir()
  on_path <- fake_exe(path_dir, "cargo-tauri")
  withr::local_envvar(PATH = path_dir)

  expect_same_path(tauri_cli_executable(), on_path)
  add_cli("2.12.6", "bin")
  add_cli("2.15.0.staging-123")  # left by a killed install
  expect_same_path(tauri_cli_executable(), file.path(root, "tauri-cli", "mac", "arm64", "2.12.6", "bin", "cargo-tauri"))
  add_cli("2.14.0")
  add_cli("2.13.0")
  expect_same_path(tauri_cli_executable(), file.path(root, "tauri-cli", "mac", "arm64", "2.13.0", "cargo-tauri"))
  expect_equal(tauri_cli_list_installed(), c("2.14.0", "2.13.0", "2.12.6"))
  expect_null(tauri_cli_executable("2.11.0"))
})

test_that("tauri_cli_version reads the version the CLI reports", {
  mockery::stub(tauri_cli_version, "run_command_safe", function(...) {
    list(status = 0L, stdout = "tauri-cli 2.13.0\n", stderr = "")
  })
  expect_equal(tauri_cli_version("/x/cargo-tauri"), "2.13.0")
  mockery::stub(tauri_cli_version, "run_command_safe", function(...) {
    list(status = 1L, stdout = "", stderr = "GLIBC_2.35 not found")
  })
  expect_null(tauri_cli_version("/x/cargo-tauri"))
})

test_that("ensure_tauri_cli reinstalls the pinned CLI when it does not run", {
  installed <- mockery::mock("/c/new/cargo-tauri")
  local_mocked_bindings(
    tauri_cli_executable = function(version = NULL) "/c/cargo-tauri",
    tauri_cli_version = function(path) NULL,
    install_tauri_cli = installed
  )
  expect_equal(ensure_tauri_cli(verbose = FALSE), "/c/new/cargo-tauri")
  args <- mockery::mock_args(installed)[[1]]
  expect_equal(args$version, "2.13.0")
  expect_true(args$force)
  expect_false(args$verbose)
})

test_that("ensure_tauri_cli reinstalls a pinned folder that reports another version", {
  installed <- mockery::mock("/c/new/cargo-tauri")
  local_mocked_bindings(
    tauri_cli_executable = function(version = NULL) "/c/cargo-tauri",
    tauri_cli_version = function(path) "2.12.0",
    install_tauri_cli = installed
  )
  expect_equal(ensure_tauri_cli(verbose = FALSE), "/c/new/cargo-tauri")
  args <- mockery::mock_args(installed)[[1]]
  expect_equal(args$version, "2.13.0")
  expect_true(args$force)
})

test_that("ensure_tauri_cli uses only the pinned CLI", {
  local_host("mac", "arm64")
  root <- local_cache_root()
  add_cli <- function(version) {
    dir <- file.path(root, "tauri-cli", "mac", "arm64", version)
    dir.create(dir, recursive = TRUE)
    file.create(file.path(dir, "cargo-tauri"))
    file.path(dir, "cargo-tauri")
  }
  path_dir <- withr::local_tempdir()
  fake_exe(path_dir, "cargo-tauri")
  withr::local_envvar(PATH = path_dir)
  add_cli("2.12.6")
  local_mocked_bindings(tauri_cli_version = function(path) {
    if (grepl("2.13.0", path, fixed = TRUE)) "2.13.0" else "2.12.6"
  })

  # Neither the cached 2.12.6 nor the CLI on PATH is used: the pin is installed.
  installed <- mockery::mock("/cache/2.13.0/cargo-tauri")
  local_mocked_bindings(install_tauri_cli = installed)
  expect_equal(ensure_tauri_cli(verbose = FALSE), "/cache/2.13.0/cargo-tauri")
  args <- mockery::mock_args(installed)[[1]]
  expect_equal(args$version, "2.13.0")
  expect_false(args$force)

  # A working pinned CLI is returned as it is.
  pinned <- add_cli("2.13.0")
  local_mocked_bindings(install_tauri_cli = function(...) stop("must not install"))
  expect_same_path(ensure_tauri_cli(verbose = FALSE), pinned)
})
