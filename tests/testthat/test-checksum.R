# Runtime download integrity: SHA-256 fetch + verification wiring.
# All network access is mocked so these run under R CMD check.

test_that("fetch_published_sha256 reads a per-asset sidecar", {
  skip_if_not_installed("mockery")
  h <- strrep("a", 64)
  mockery::stub(fetch_published_sha256, "readLines",
                function(...) paste0(h, "  portable-r-4.6.1-macos-arm64.tar.gz"))
  expect_equal(fetch_published_sha256("https://example/x.tar.gz.sha256"), h)
})

test_that("fetch_published_sha256 matches a filename within SHA256SUMS", {
  skip_if_not_installed("mockery")
  ha <- strrep("a", 64)
  hb <- strrep("b", 64)
  lines <- c(
    paste0(ha, "  cpython-3.10.20+20260623-aarch64-apple-darwin-install_only.tar.gz"),
    paste0(hb, "  cpython-3.14.6+20260623-aarch64-apple-darwin-install_only.tar.gz")
  )
  mockery::stub(fetch_published_sha256, "readLines", function(...) lines)
  expect_equal(
    fetch_published_sha256("https://example/SHA256SUMS",
                           "cpython-3.14.6+20260623-aarch64-apple-darwin-install_only.tar.gz"),
    hb
  )
  expect_null(fetch_published_sha256("https://example/SHA256SUMS", "no-such-file.tar.gz"))
})

test_that("fetch_published_sha256 strips a binary marker and ignores non-hash lines", {
  skip_if_not_installed("mockery")
  h <- strrep("c", 64)
  lines <- c("# a comment", paste0(h, " *portable-r-4.6.1-macos-arm64.tar.gz"))
  mockery::stub(fetch_published_sha256, "readLines", function(...) lines)
  expect_equal(
    fetch_published_sha256("https://example/SHA256SUMS", "portable-r-4.6.1-macos-arm64.tar.gz"),
    h
  )
})

test_that("fetch_published_sha256 returns NULL on fetch error or empty file", {
  skip_if_not_installed("mockery")
  mockery::stub(fetch_published_sha256, "readLines", function(...) stop("network down"))
  expect_null(fetch_published_sha256("https://example/x.sha256"))

  mockery::stub(fetch_published_sha256, "readLines", function(...) character(0))
  expect_null(fetch_published_sha256("https://example/x.sha256"))
})

test_that("r_expected_sha256 queries the .sha256 sidecar of the archive URL", {
  skip_if_not_installed("mockery")
  rec <- mockery::mock(NULL)
  mockery::stub(r_expected_sha256, "r_download_url",
                function(...) "https://example/portable-r-4.4.1-macos-arm64.tar.gz")
  mockery::stub(r_expected_sha256, "fetch_published_sha256",
                function(checksum_url, asset_filename = NULL) {
                  rec(url = checksum_url, file = asset_filename)
                  strrep("a", 64)
                })
  expect_equal(r_expected_sha256("4.4.1", "mac", "arm64"), strrep("a", 64))
  captured <- mockery::mock_args(rec)[[1]]
  expect_equal(captured$url, "https://example/portable-r-4.4.1-macos-arm64.tar.gz.sha256")
  expect_null(captured$file)
})

test_that("python_expected_sha256 queries SHA256SUMS with the asset filename", {
  skip_if_not_installed("mockery")
  rec <- mockery::mock(NULL)
  mockery::stub(python_expected_sha256, "fetch_published_sha256",
                function(checksum_url, asset_filename = NULL) {
                  rec(url = checksum_url, file = asset_filename)
                  strrep("b", 64)
                })
  expect_equal(python_expected_sha256("3.14.6", "mac", "arm64", "20260623"), strrep("b", 64))
  captured <- mockery::mock_args(rec)[[1]]
  expect_match(captured$url,
               "python-build-standalone/releases/download/20260623/SHA256SUMS",
               fixed = TRUE)
  expect_equal(captured$file,
               "cpython-3.14.6+20260623-aarch64-apple-darwin-install_only.tar.gz")
})

test_that("install_r_portable passes the published checksum to the download helper", {
  skip_if_not_installed("mockery")
  rec <- mockery::mock(NULL)
  mockery::stub(install_r_portable, "r_expected_sha256", function(...) strrep("a", 64))
  mockery::stub(install_r_portable, "r_install_path", function(...) "/tmp/r")
  mockery::stub(install_r_portable, "r_download_url", function(...) "https://example/r.tar.gz")
  mockery::stub(install_r_portable, "r_executable", function(...) "/tmp/r/bin/Rscript")
  mockery::stub(install_r_portable, "r_is_installed", function(...) FALSE)
  mockery::stub(install_r_portable, "download_and_extract_portable_tool",
                function(..., expected_sha256 = NULL) {
                  rec(expected_sha256 = expected_sha256)
                  invisible("/tmp/r")
                })
  install_r_portable(version = "4.4.1", platform = "mac", arch = "arm64", verbose = FALSE)
  expect_equal(mockery::mock_args(rec)[[1]]$expected_sha256, strrep("a", 64))
})

# A portable R 4.4.1 and a portable Python of the pinned version, both for Apple
# silicon, as small archives on disk. The installers download them into an empty
# cache and find no published checksum.
local_runtime_archives <- function(env = parent.frame()) {
  dir <- withr::local_tempdir(.local_envir = env)
  archive <- function(name, exe) {
    root <- file.path(dir, name)
    dir.create(file.path(root, dirname(exe)), recursive = TRUE)
    writeLines("#!/bin/sh", file.path(root, exe))
    out <- file.path(dir, paste0(name, ".tar.gz"))
    withr::with_dir(root, utils::tar(out, ".", compression = "gzip", tar = "internal"))
    path <- normalizePath(out, winslash = "/")
    paste0("file://", if (startsWith(path, "/")) "" else "/", path)
  }
  r_url <- archive("r", "portable-r-4.4.1-macos-arm64/bin/Rscript")
  py_url <- archive("py", "python/bin/python3")
  local_cache_root(env)
  testthat::local_mocked_bindings(
    r_download_url = function(...) r_url,
    python_download_url = function(...) py_url,
    fetch_published_sha256 = function(...) NULL,
    .env = env
  )
}

test_that("the runtime installers warn that a checksum is missing, and go on", {
  local_runtime_archives()
  python <- SHINYTAURI_DEFAULTS$runtime_versions$python$version
  installers <- list(
    R = function(...) install_r_portable("4.4.1", "mac", "arm64", verbose = FALSE, ...),
    Python = function(...) install_python_standalone(python, "mac", "arm64", verbose = FALSE, ...)
  )
  for (name in names(installers)) {
    install <- installers[[name]]
    expect_warning(path <- install(), paste("checksum for", name),
                   class = "shinytauri_checksum_unavailable")
    expect_true(dir.exists(path))

    # Nothing is downloaded now, so there is nothing to warn about.
    expect_no_warning(again <- install())
    expect_same_path(again, path)

    expect_warning(install(force = TRUE), class = "shinytauri_checksum_unavailable")
  }
  expect_false(is.null(r_executable("4.4.1", "mac", "arm64")))
  expect_false(is.null(python_executable(python, "mac", "arm64")))
})

test_that("a build of a bundled app warns once that a checksum is missing", {
  local_runtime_archives()
  config <- list(dependencies = list(r = list(version = "4.4.1")))
  for (type in c("r-shiny", "py-shiny")) {
    build <- function() {
      embed_bundled_runtime(withr::local_tempdir(), type, config, "mac", "arm64",
                            prune = FALSE, verbose = FALSE)
    }
    warned <- capture_warnings(build())
    expect_length(warned, 1)
    expect_match(warned, "Could not fetch the published SHA-256", fixed = TRUE)
    expect_no_warning(build())
  }
})

test_that("generate_runtime_manifest embeds sha256 when available and omits it otherwise", {
  skip_if_not_installed("mockery")
  mockery::stub(generate_runtime_manifest, "r_download_url",
                function(...) "https://example/r.tar.gz")

  mockery::stub(generate_runtime_manifest, "r_expected_sha256", function(...) strrep("a", 64))
  m <- jsonlite::fromJSON(generate_runtime_manifest("4.4.1", "mac", "arm64"))
  expect_equal(m$sha256, strrep("a", 64))

  mockery::stub(generate_runtime_manifest, "r_expected_sha256", function(...) NULL)
  expect_warning(manifest <- generate_runtime_manifest("4.4.1", "mac", "arm64"),
                 "Apps made from this build download R without checking it.", fixed = TRUE,
                 class = "shinytauri_checksum_unavailable")
  expect_null(jsonlite::fromJSON(manifest)$sha256)
})

test_that("generate_python_runtime_manifest warns when it has no checksum to embed", {
  python <- SHINYTAURI_DEFAULTS$runtime_versions$python$version
  generate <- function() generate_python_runtime_manifest(python, "mac", "arm64")

  local_mocked_bindings(fetch_published_sha256 = function(...) strrep("b", 64))
  expect_no_warning(manifest <- generate())
  expect_equal(jsonlite::fromJSON(manifest)$sha256, strrep("b", 64))

  local_mocked_bindings(fetch_published_sha256 = function(...) NULL)
  expect_warning(manifest <- generate(),
                 "Apps made from this build download Python without checking it.", fixed = TRUE,
                 class = "shinytauri_checksum_unavailable")
  expect_null(jsonlite::fromJSON(manifest)$sha256)
})

test_that("an auto-download export warns that its apps get no checksum, also when quiet", {
  local_fake_tauri_build()
  local_no_r_lookup()
  local_no_repo_check()
  local_no_sysreqs_lookup()
  skip_if_not_installed("renv")
  local_mocked_bindings(fetch_published_sha256 = function(...) NULL)

  warned <- capture_warnings(
    export(local_stub_app(), file.path(withr::local_tempdir(), "out"),
           runtime_strategy = "auto-download", verbose = FALSE)
  )
  expect_length(warned, 1)
  expect_match(warned, "Apps made from this build download R without checking it.", fixed = TRUE)
})
