test_that("rustup_init_url pins the rustup release", {
  expect_equal(rustup_init_url("aarch64-apple-darwin"),
               "https://static.rust-lang.org/rustup/archive/1.29.3/aarch64-apple-darwin/rustup-init")
  expect_equal(rustup_init_url("x86_64-pc-windows-msvc"),
               "https://static.rust-lang.org/rustup/archive/1.29.3/x86_64-pc-windows-msvc/rustup-init.exe")
})

test_that("download_rustup_init checks the published checksum and makes rustup-init executable", {
  dest <- withr::local_tempdir()
  sums <- mockery::mock(sha256_of_lines("fake rustup-init"))
  mockery::stub(download_rustup_init, "fetch_published_sha256", sums)
  mockery::stub(download_rustup_init, "utils::download.file", function(url, destfile, ...) {
    writeLines("fake rustup-init", destfile)
    0L
  })
  path <- download_rustup_init("aarch64-apple-darwin", dest, verbose = FALSE)
  expect_equal(basename(path), "rustup-init")
  expect_equal(mockery::mock_args(sums)[[1]][[1]],
               paste0(rustup_init_url("aarch64-apple-darwin"), ".sha256"))
  skip_on_os("windows")
  expect_equal(unname(file.access(path, 1)), 0L)
})

test_that("download_rustup_init refuses a mismatched or missing checksum", {
  dest <- withr::local_tempdir()
  mockery::stub(download_rustup_init, "utils::download.file", function(url, destfile, ...) {
    writeLines("tampered", destfile)
    0L
  })
  mockery::stub(download_rustup_init, "fetch_published_sha256", function(...) strrep("0", 64))
  expect_error(download_rustup_init("aarch64-apple-darwin", dest, verbose = FALSE),
               class = "shinytauri_checksum_mismatch")
  expect_equal(list.files(dest), character(0))

  mockery::stub(download_rustup_init, "fetch_published_sha256", function(...) NULL)
  mockery::stub(download_rustup_init, "utils::download.file", function(...) stop("must not download"))
  expect_error(download_rustup_init("aarch64-apple-darwin", dest, verbose = FALSE),
               class = "shinytauri_checksum_unavailable")
})

# Stand in for rustup: record each call, and lay out the toolchain it would install.
local_fake_rustup <- function(root, toolchain, targets = NULL, status = 0L, env = parent.frame()) {
  calls <- mockery::mock()
  testthat::local_mocked_bindings(
    run_toolchain_install = function(command, args, env = NULL, verbose = TRUE) {
      calls(command = command, args = args, env = env)
      if (status == 0L) fake_toolchain(root, toolchain, targets %||% sub("^[^-]+-", "", toolchain))
      list(status = status, stdout = "", stderr = "error: could not download file")
    },
    .env = env
  )
  calls
}

test_that("install_rust runs rustup-init into the cache with the pinned toolchain", {
  local_host("mac", "arm64")
  root <- local_cache_root()
  local_mocked_bindings(
    find_system_rustup = function() NULL,
    download_rustup_init = function(host, dest_dir, verbose = TRUE) file.path(dest_dir, "rustup-init")
  )
  calls <- local_fake_rustup(root, "1.100.1-aarch64-apple-darwin",
                             c("aarch64-apple-darwin", "x86_64-apple-darwin"))

  bin <- install_rust(arch = c("arm64", "x64"), verbose = FALSE)

  call <- mockery::mock_args(calls)[[1]]
  expect_equal(basename(call$command), "rustup-init")
  expect_equal(call$args, c("-y", "--no-modify-path", "--profile", "minimal",
                            "--default-toolchain", "1.100.1",
                            "--default-host", "aarch64-apple-darwin",
                            "--target", "x86_64-apple-darwin"))
  expect_true("current" %in% call$env)
  expect_same_path(call$env[["RUSTUP_HOME"]], file.path(root, "rust", "rustup"))
  expect_same_path(call$env[["CARGO_HOME"]], file.path(root, "rust", "cargo"))
  expect_equal(call$env[["RUSTUP_INIT_SKIP_PATH_CHECK"]], "yes")
  expect_same_path(bin, file.path(root, "rust", "rustup", "toolchains", "1.100.1-aarch64-apple-darwin", "bin"))
})

test_that("install_rust adds a toolchain with the rustup it cached before", {
  local_host("mac", "arm64")
  root <- local_cache_root()
  rustup <- file.path(root, "rust", "cargo", "bin", "rustup")
  dir.create(dirname(rustup), recursive = TRUE)
  file.create(rustup)
  local_mocked_bindings(download_rustup_init = function(...) stop("must not download"))
  calls <- local_fake_rustup(root, "1.99.0-aarch64-apple-darwin")

  install_rust(version = "1.99.0", verbose = FALSE)

  call <- mockery::mock_args(calls)[[1]]
  expect_same_path(call$command, rustup)
  expect_equal(call$args, c("toolchain", "install", "1.99.0", "--profile", "minimal", "--no-self-update"))
  expect_same_path(call$env[["RUSTUP_HOME"]], file.path(root, "rust", "rustup"))
})

test_that("install_rust uses a system rustup and installs nothing into the cache", {
  local_host("mac", "arm64")
  root <- local_cache_root()
  run <- mockery::mock(list(status = 0L, stdout = "", stderr = ""), cycle = TRUE)
  local_mocked_bindings(
    find_system_rustup = function() "/fake/rustup",
    download_rustup_init = function(...) stop("must not download"),
    rustup_toolchain_bin = function(rustup, toolchain) "/fake/toolchains/1.100.1/bin",
    run_toolchain_install = run
  )

  bin <- install_rust(arch = c("arm64", "x64"), verbose = FALSE)

  calls <- mockery::mock_args(run)
  expect_equal(calls[[1]][[1]], "/fake/rustup")
  expect_equal(calls[[1]][[2]], c("toolchain", "install", "1.100.1", "--profile", "minimal", "--no-self-update"))
  expect_equal(calls[[2]][[2]], c("target", "add", "--toolchain", "1.100.1", "x86_64-apple-darwin"))
  expect_equal(bin, "/fake/toolchains/1.100.1/bin")
  expect_false(dir.exists(file.path(root, "rust")))
})

test_that("install_rust returns early when the toolchain and targets are cached", {
  local_host("mac", "arm64")
  root <- local_cache_root()
  fake_toolchain(root, "1.100.1-aarch64-apple-darwin")
  dir.create(file.path(root, "rust", "cargo", "bin"), recursive = TRUE)
  file.create(file.path(root, "rust", "cargo", "bin", "rustup"))
  local_mocked_bindings(run_toolchain_install = function(...) stop("must not install"))
  expect_same_path(install_rust(verbose = FALSE),
                   file.path(root, "rust", "rustup", "toolchains", "1.100.1-aarch64-apple-darwin", "bin"))
})

test_that("install_rust(force = TRUE) starts over from rustup-init", {
  local_host("mac", "arm64")
  root <- local_cache_root()
  fake_toolchain(root, "1.100.1-aarch64-apple-darwin")
  sentinel <- file.path(root, "rust", "cargo", "registry", "old")
  dir.create(dirname(sentinel), recursive = TRUE)
  file.create(sentinel)
  local_mocked_bindings(
    find_system_rustup = function() NULL,
    download_rustup_init = function(host, dest_dir, verbose = TRUE) file.path(dest_dir, "rustup-init")
  )
  calls <- local_fake_rustup(root, "1.100.1-aarch64-apple-darwin")

  install_rust(force = TRUE, verbose = FALSE)

  expect_false(file.exists(sentinel))
  expect_equal(basename(mockery::mock_args(calls)[[1]]$command), "rustup-init")
})

test_that("install_rust rejects a version rustup would not understand", {
  expect_error(install_rust(version = "latest", verbose = FALSE),
               class = "shinytauri_invalid_rust_version")
  expect_error(install_rust(version = "1.100.1; rm -rf /", verbose = FALSE),
               class = "shinytauri_invalid_rust_version")
})

test_that("install_rust stops with rustup's output when the install fails", {
  local_host("mac", "arm64")
  root <- local_cache_root()
  local_mocked_bindings(
    find_system_rustup = function() NULL,
    download_rustup_init = function(host, dest_dir, verbose = TRUE) file.path(dest_dir, "rustup-init")
  )
  local_fake_rustup(root, "1.100.1-aarch64-apple-darwin", status = 1L)
  expect_error(install_rust(verbose = FALSE), "could not download file",
               class = "shinytauri_rust_install_failed")
})

test_that("install_rust stops on Windows before downloading when the C++ build tools are missing", {
  local_host("win", "x64")
  local_cache_root()
  local_mocked_bindings(
    find_msvc = function(...) NULL,
    find_system_rustup = function() NULL,
    download_rustup_init = function(...) stop("must not download"),
    run_toolchain_install = function(...) stop("must not install")
  )
  expect_error(install_rust(verbose = FALSE), class = "shinytauri_msvc_missing")
})

test_that("run_toolchain_install reports failure without throwing", {
  res <- run_toolchain_install("shinytauri-no-such-command-xyz", "--version", verbose = FALSE)
  expect_false(res$status == 0)
  skip_on_os("windows")
  res <- run_toolchain_install("sh", c("-c", "echo out; echo err >&2; exit 3"), verbose = FALSE)
  expect_equal(res$status, 3L)
  expect_match(res$stderr, "err", fixed = TRUE)
})
