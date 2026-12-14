# tests/testthat/test-runtime.R

test_that("r_download_url constructs correct URL for macOS arm64", {
  url <- r_download_url("4.4.0", "mac", "arm64")
  expect_true(grepl("4.4.0", url))
  expect_true(grepl("arm64", url))
  expect_true(grepl("portable-r-macos", url))
  expect_true(grepl("tar\\.gz$", url))
})

test_that("r_download_url constructs correct URL for macOS x64", {
  url <- r_download_url("4.4.0", "mac", "x64")
  expect_true(grepl("4.4.0", url))
  expect_true(grepl("x86_64", url))
  expect_true(grepl("portable-r-macos", url))
})

test_that("r_download_url constructs correct URL for Windows x64", {
  url <- r_download_url("4.4.0", "win", "x64")
  expect_true(grepl("4.4.0", url))
  expect_true(grepl("portable-r-windows", url))
  expect_true(grepl("zip$", url))
})

test_that("r_download_url errors for Linux", {
  expect_error(r_download_url("4.4.0", "linux", "x64"), "not yet supported")
})

test_that("r_install_path returns correct cache path", {
  local_cache_root()
  path <- r_install_path("4.4.0", "mac", "arm64")
  expect_true(grepl("r", path, ignore.case = TRUE))
  expect_true(grepl("4.4.0", path))
  expect_true(grepl("mac", path))
  expect_true(grepl("arm64", path))
})

test_that("r_install_path uses current platform/arch when NULL", {
  local_cache_root()
  path <- r_install_path("4.4.0")
  expect_true(nzchar(path))
  expect_true(grepl("4.4.0", path))
})

test_that("r_is_installed returns FALSE for non-existent version", {
  local_cache_root()
  expect_false(r_is_installed("99.99.99"))
})

test_that("r_executable returns correct path structure for mac", {
  local_cache_root()
  mockery::stub(r_executable, "detect_current_platform", function() "mac")
  mockery::stub(r_executable, "detect_current_arch", function() "arm64")
  mockery::stub(r_executable, "fs::file_exists", function(path) TRUE)

  result <- r_executable("4.4.0", "mac", "arm64")
  expect_true(grepl("Rscript", result))
  # portable-r layout: portable-r-{version}-macos-{arch}/bin/Rscript
  expect_true(grepl("portable-r.*bin.*Rscript", result) || grepl("bin.*Rscript", result))
})

test_that("r_executable returns correct path structure for win", {
  local_cache_root()
  mockery::stub(r_executable, "detect_current_platform", function() "win")
  mockery::stub(r_executable, "detect_current_arch", function() "x64")
  mockery::stub(r_executable, "fs::file_exists", function(path) TRUE)

  result <- r_executable("4.4.0", "win", "x64")
  expect_true(grepl("Rscript.exe", result))
})

test_that("r_executable returns NULL when not installed", {
  local_cache_root()
  mockery::stub(r_executable, "detect_current_platform", function() "mac")
  mockery::stub(r_executable, "detect_current_arch", function() "arm64")
  mockery::stub(r_executable, "fs::file_exists", function(path) FALSE)

  result <- r_executable("4.4.0", "mac", "arm64")
  expect_null(result)
})

test_that("install_r_portable validates version format", {
  expect_error(install_r_portable(version = "not-a-version"), "version")
})

test_that("generate_runtime_manifest creates valid JSON", {
  skip_if_not_installed("mockery")
  # Keep manifest generation offline; the published-checksum lookup is covered
  # in test-checksum.R.
  mockery::stub(generate_runtime_manifest, "r_expected_sha256", function(...) strrep("a", 64))
  manifest <- generate_runtime_manifest("4.4.0", "mac", "arm64")
  parsed <- jsonlite::fromJSON(manifest, simplifyVector = FALSE)

  expect_equal(parsed$language, "r")
  expect_equal(parsed$version, "4.4.0")
  expect_true(grepl("4.4.0", parsed$download_url))
  expect_true(grepl("R-4.4.0", parsed$install_path))
  expect_equal(parsed$platform, "mac")
  expect_equal(parsed$arch, "arm64")
})

test_that("generate_runtime_manifest uses current platform when NULL", {
  # Uses current platform; on Linux this hits r_download_url() which
  # aborts because portable-r has no Linux builds.
  skip_on_os("linux")
  skip_if_not_installed("mockery")
  mockery::stub(generate_runtime_manifest, "r_expected_sha256", function(...) strrep("a", 64))
  manifest <- generate_runtime_manifest("4.4.0")
  parsed <- jsonlite::fromJSON(manifest, simplifyVector = FALSE)

  expect_true(nzchar(parsed$platform))
  expect_true(nzchar(parsed$arch))
})

# --- Python runtime functions ---

test_that("python_download_url constructs correct URL for macOS", {
  url <- python_download_url("3.12.0", "mac", "arm64", release_date = "20251007")
  expect_true(grepl("3.12.0", url))
  expect_true(grepl("aarch64", url) || grepl("arm64", url))
})

test_that("python_download_url constructs correct URL for Windows", {
  url <- python_download_url("3.12.0", "win", "x64", release_date = "20251007")
  expect_true(grepl("3.12.0", url))
  expect_true(grepl("x86_64", url) || grepl("x64", url))
})

test_that("python_download_url constructs correct URL for Linux", {
  url <- python_download_url("3.12.0", "linux", "x64", release_date = "20251007")
  expect_true(grepl("3.12.0", url))
  expect_true(grepl("x86_64", url))
})

test_that("python_install_path returns correct cache path", {
  local_cache_root()
  path <- python_install_path("3.12.0", "mac", "arm64")
  expect_true(grepl("python", path, ignore.case = TRUE))
  expect_true(grepl("3.12.0", path))
})

test_that("python_is_installed returns FALSE for non-existent version", {
  local_cache_root()
  expect_false(python_is_installed("99.99.99"))
})

test_that("python_executable returns correct path for mac", {
  local_cache_root()
  mockery::stub(python_executable, "detect_current_platform", function() "mac")
  mockery::stub(python_executable, "detect_current_arch", function() "arm64")
  mockery::stub(python_executable, "fs::file_exists", function(path) TRUE)
  result <- python_executable("3.12.0", "mac", "arm64")
  expect_true(grepl("python", result))
})

test_that("python_executable returns NULL when not installed", {
  local_cache_root()
  mockery::stub(python_executable, "detect_current_platform", function() "mac")
  mockery::stub(python_executable, "detect_current_arch", function() "arm64")
  mockery::stub(python_executable, "fs::file_exists", function(path) FALSE)
  result <- python_executable("3.12.0", "mac", "arm64")
  expect_null(result)
})

test_that("install_python_standalone validates version format", {
  expect_error(install_python_standalone(version = "not-a-version"), "version")
})

test_that("generate_python_runtime_manifest creates valid JSON", {
  skip_if_not_installed("mockery")
  mockery::stub(generate_python_runtime_manifest, "resolve_python_pbs", function(v) {
    list(version = v, release = "20250101")
  })
  mockery::stub(generate_python_runtime_manifest, "python_expected_sha256", function(...) strrep("a", 64))
  manifest <- generate_python_runtime_manifest("3.12.0", "mac", "arm64")
  parsed <- jsonlite::fromJSON(manifest, simplifyVector = FALSE)
  expect_equal(parsed$language, "python")
  expect_equal(parsed$version, "3.12.0")
  expect_true(grepl("3.12.0", parsed$download_url))
  expect_equal(parsed$platform, "mac")
  expect_equal(parsed$arch, "arm64")
})

# --- download_and_extract_portable_tool: abort when executable missing ---

# --- resolve_backend_module: correct backend module for each strategy/type ---

test_that("resolve_backend_module returns shinylive for shinylive strategy", {
  expect_equal(resolve_backend_module("r-shiny",  "shinylive"), "shinylive")
  expect_equal(resolve_backend_module("py-shiny", "shinylive"), "shinylive")
})

test_that("resolve_backend_module returns native-r for r-* types with native strategies", {
  expect_equal(resolve_backend_module("r-shiny", "system"),        "native-r")
  expect_equal(resolve_backend_module("r-shiny", "bundled"),       "native-r")
  expect_equal(resolve_backend_module("r-shiny", "auto-download"), "native-r")
})

test_that("resolve_backend_module returns native-py for py-* types with native strategies", {
  expect_equal(resolve_backend_module("py-shiny", "system"),        "native-py")
  expect_equal(resolve_backend_module("py-shiny", "bundled"),       "native-py")
  expect_equal(resolve_backend_module("py-shiny", "auto-download"), "native-py")
})

test_that("resolve_backend_module returns container for container strategy", {
  expect_equal(resolve_backend_module("r-shiny",  "container"), "container")
  expect_equal(resolve_backend_module("py-shiny", "container"), "container")
})

test_that("resolve_backend_module aborts for unknown runtime strategy", {
  expect_error(
    resolve_backend_module("r-shiny", "unknown-strategy"),
    "Unknown runtime strategy"
  )
})

# --- build_tauri_app: multi-platform abort guard ---

test_that("build_tauri_app aborts for bundled strategy with multiple platforms", {
  tmp <- withr::local_tempdir()
  out <- file.path(tmp, "out")
  expect_error(
    build_tauri_app(tmp, out, app_name = "test", app_type = "r-shiny",
                       runtime_strategy = "bundled",
                       platform = c("mac", "win"), arch = "x64",
                       verbose = FALSE),
    "one platform and architecture"
  )
})

test_that("build_tauri_app aborts for bundled strategy with multiple architectures", {
  tmp <- withr::local_tempdir()
  out <- file.path(tmp, "out")
  expect_error(
    build_tauri_app(tmp, out, app_name = "test", app_type = "r-shiny",
                       runtime_strategy = "bundled",
                       platform = "mac", arch = c("x64", "arm64"),
                       verbose = FALSE),
    "one platform and architecture"
  )
})

test_that("build_tauri_app aborts for auto-download strategy with multiple platforms", {
  tmp <- withr::local_tempdir()
  out <- file.path(tmp, "out")
  expect_error(
    build_tauri_app(tmp, out, app_name = "test", app_type = "py-shiny",
                       runtime_strategy = "auto-download",
                       platform = c("mac", "win"), arch = "x64",
                       verbose = FALSE),
    "one platform and architecture"
  )
})

# Tauri builds only for the system it runs on, so several platforms
# now stop at the host check, past check_single_target(), and several
# architectures of the host build.

test_that("build_tauri_app does not abort for system strategy with multiple platforms", {
  app <- local_stub_app()
  local_fake_tauri_build()
  out <- file.path(withr::local_tempdir(), "out")
  expect_error(
    build_tauri_app(app, out, app_name = "test", app_type = "r-shiny",
                       runtime_strategy = "system",
                       platform = c("mac", "win"), arch = "x64",
                       verbose = FALSE),
    class = "shinytauri_cross_build"
  )
  expect_no_error(
    build_tauri_app(app, out, app_name = "test", app_type = "r-shiny",
                       runtime_strategy = "system",
                       platform = "mac", arch = c("x64", "arm64"),
                       verbose = FALSE)
  )
})

test_that("build_tauri_app does not abort for container strategy with multiple platforms", {
  app <- local_stub_app()
  local_fake_tauri_build()
  local_no_r_lookup()
  local_mocked_bindings(query_sysreqs = function(...) character(0))
  out <- file.path(withr::local_tempdir(), "out")
  expect_error(
    build_tauri_app(app, out, app_name = "test", app_type = "r-shiny",
                       runtime_strategy = "container",
                       platform = c("mac", "win"), arch = "x64",
                       verbose = FALSE),
    class = "shinytauri_cross_build"
  )
  expect_no_error(
    build_tauri_app(app, out, app_name = "test", app_type = "r-shiny",
                       runtime_strategy = "container",
                       platform = "mac", arch = c("x64", "arm64"),
                       verbose = FALSE)
  )
})

test_that("build_tauri_app does not abort for shinylive strategy with multiple platforms", {
  site <- withr::local_tempdir()
  writeLines("<html></html>", file.path(site, "index.html"))
  local_fake_tauri_build()
  out <- file.path(withr::local_tempdir(), "out")
  expect_error(
    build_tauri_app(site, out, app_name = "test", app_type = "r-shiny",
                       runtime_strategy = "shinylive",
                       platform = c("mac", "win"), arch = "x64",
                       verbose = FALSE),
    class = "shinytauri_cross_build"
  )
  expect_no_error(
    build_tauri_app(site, out, app_name = "test", app_type = "r-shiny",
                       runtime_strategy = "shinylive",
                       platform = "mac", arch = c("x64", "arm64"),
                       verbose = FALSE)
  )
})

test_that("build_tauri_app builds a bundled R app for one platform and arch", {
  app <- local_stub_app()
  local_fake_tauri_build()
  local_no_r_lookup()
  embed <- mockery::mock()
  local_mocked_bindings(embed_r_runtime = function(output_dir, ...) embed(output_dir))
  out <- file.path(withr::local_tempdir(), "out")
  expect_no_error(
    build_tauri_app(app, out, app_name = "test", app_type = "r-shiny",
                       runtime_strategy = "bundled",
                       platform = "mac", arch = "arm64",
                       verbose = FALSE)
  )
  mockery::expect_called(embed, 1)
  expect_same_path(mockery::mock_args(embed)[[1]][[1]], fs::path(out, "resources"))
})

test_that("auto-download builds without embedding", {
  app <- local_stub_app()
  local_fake_tauri_build()
  embed <- mockery::mock()
  local_mocked_bindings(embed_r_runtime = function(...) embed())
  out <- file.path(withr::local_tempdir(), "out")
  expect_no_error(
    build_tauri_app(app, out, app_type = "r-shiny", runtime_strategy = "auto-download",
                    platform = "mac", arch = "arm64", verbose = FALSE)
  )
  mockery::expect_called(embed, 0)
  expect_false(dir.exists(file.path(out, "resources", "runtime")))
})

test_that("the cached runtime and the embedded one are the same version", {
  app <- local_stub_app()
  local_fake_tauri_build()
  rt <- withr::local_tempdir()
  rec <- new.env()
  rec$n <- 0L
  # Without dependencies.r.version each lookup may name a newer R.
  local_mocked_bindings(
    resolve_runtime_version = function(runtime, config, platform = NULL) {
      rec$n <- rec$n + 1L
      paste0("4.6.", rec$n)
    },
    cached_runtime_dir = function(language, version, platform, arch, verbose) {
      rec$cached <- version
      rt
    },
    embed_r_runtime = function(output_dir, packages, repos, version, ...) {
      rec$embedded <- version
      invisible(fs::path(output_dir, "runtime", "R"))
    }
  )
  build_tauri_app(app, file.path(withr::local_tempdir(), "out"),
                  runtime_strategy = "bundled", platform = "mac", arch = "arm64",
                  verbose = FALSE)
  expect_false(is.null(rec$cached))
  expect_equal(rec$embedded, rec$cached)
})

# --- download_and_extract_portable_tool: abort when executable missing ---

test_that("download_and_extract_portable_tool aborts (not warns) when executable not found", {
  tmp <- withr::local_tempdir()
  install_path <- file.path(tmp, "install")

  # Stub network download to write an empty file (the real content is not needed).
  mockery::stub(
    download_and_extract_portable_tool, "utils::download.file",
    function(url, destfile, ...) invisible(file.create(destfile))
  )
  # Stub extraction: silently create some content in the staging dir so
  # fs::file_move(staging, install_path) succeeds normally.
  mockery::stub(
    download_and_extract_portable_tool, "utils::untar",
    function(tarfile, exdir, ...) dir.create(file.path(exdir, "content"))
  )

  # executable_finder returns NULL -> should abort, not merely warn.
  expect_error(
    download_and_extract_portable_tool(
      label = "TestTool",
      version = "1.0.0",
      install_path = install_path,
      download_url = "https://example.com/tool-1.0.0.tar.gz",
      executable_finder = function() NULL,
      verbose = FALSE
    ),
    class = "rlang_error"
  )
})

# --- build_tauri_app: delegates bundled embedding to the shared helpers ---

test_that("build_tauri_app delegates bundled R embedding to embed_r_runtime with direct deps", {
  skip_if_not_installed("mockery")
  tmp <- withr::local_tempdir()
  app_dir <- fs::path(tmp, "app"); fs::dir_create(app_dir)
  writeLines("library(shiny)", fs::path(app_dir, "app.R"))
  out <- fs::path(tmp, "out")

  local_fake_tauri_build()
  embed_rec <- mockery::mock()
  local_mocked_bindings(
    # The dependency manifest that export() leaves in the app it converts.
    copy_app_files = function(app_dir, output_dir, app_type, ...) {
      dep_dir <- fs::path(output_dir, "resources", "app")
      fs::dir_create(dep_dir, recurse = TRUE)
      jsonlite::write_json(
        list(language = "r",
             packages = c("shiny", "bslib"),
             repos = "https://cloud.r-project.org"),
        fs::path(dep_dir, "dependencies.json"), auto_unbox = TRUE
      )
      invisible(TRUE)
    },
    resolve_runtime_version = function(runtime, config, platform = NULL) "4.4.1",
    embed_r_runtime = function(output_dir, packages, repos, version, platform, arch, verbose,
                               prune, local_packages) {
      embed_rec(output_dir = output_dir, packages = packages, repos = repos,
                version = version, platform = platform, arch = arch, prune = prune,
                local_packages = local_packages)
      invisible(fs::path(output_dir, "runtime", "R"))
    }
  )

  build_tauri_app(app_dir, out, app_name = "test", app_type = "r-shiny",
                  runtime_strategy = "bundled",
                  platform = "mac", arch = "arm64", verbose = FALSE)

  embed_args <- mockery::mock_args(embed_rec)[[1]]
  expect_false(is.null(embed_args))
  expect_same_path(embed_args$output_dir, fs::path(out, "resources"))
  expect_equal(embed_args$packages, c("shiny", "bslib"))
  expect_equal(embed_args$repos, "https://cloud.r-project.org")
  expect_equal(embed_args$version, "4.4.1")
  expect_equal(embed_args$platform, "mac")
  expect_equal(embed_args$arch, "arm64")
  expect_true(embed_args$prune)   # dependencies.r.prune defaults to TRUE
  expect_equal(embed_args$local_packages, character(0))
})

test_that("build_tauri_app passes dependencies.r.prune from config to embed_r_runtime", {
  skip_if_not_installed("mockery")

  tmp <- withr::local_tempdir()
  app_dir <- fs::path(tmp, "app"); fs::dir_create(app_dir)
  writeLines("library(shiny)", fs::path(app_dir, "app.R"))

  local_fake_tauri_build()
  embed_rec <- mockery::mock()
  local_mocked_bindings(
    resolve_runtime_version = function(runtime, config, platform = NULL) "4.6.1",
    embed_r_runtime = function(output_dir, packages, repos, version, platform, arch, verbose,
                               prune, local_packages) {
      embed_rec(prune = prune, local_packages = local_packages)
      invisible(fs::path(output_dir, "runtime", "R"))
    }
  )

  build_tauri_app(app_dir, fs::path(tmp, "out"), app_type = "r-shiny",
                  runtime_strategy = "bundled", platform = "mac", arch = "arm64",
                  config = list(dependencies = list(r = list(prune = FALSE))),
                  verbose = FALSE)
  expect_false(mockery::mock_args(embed_rec)[[1]]$prune)
  expect_equal(mockery::mock_args(embed_rec)[[1]]$local_packages, character(0))

  # A quoted "false" in a config built in R also turns pruning off, with a
  # single warning from the up-front check.
  quoted_rec <- mockery::mock()
  withCallingHandlers(
    build_tauri_app(app_dir, fs::path(tmp, "out2"), app_type = "r-shiny",
                    runtime_strategy = "bundled", platform = "mac", arch = "arm64",
                    config = list(dependencies = list(r = list(prune = "false"))),
                    verbose = FALSE),
    shinytauri_quoted_flag = function(w) {
      quoted_rec()
      invokeRestart("muffleWarning")
    }
  )
  mockery::expect_called(quoted_rec, 1)
  # The second build is the recorder's second call.
  expect_false(mockery::mock_args(embed_rec)[[2]]$prune)
})

test_that("build_tauri_app rejects a bad dependencies.r.prune before touching output or runtimes", {
  tmp <- withr::local_tempdir()
  app_dir <- fs::path(tmp, "app"); fs::dir_create(app_dir)
  writeLines("library(shiny)", fs::path(app_dir, "app.R"))
  out <- fs::path(tmp, "out"); fs::dir_create(out)
  writeLines("previous build", fs::path(out, "previous.txt"))

  # The real embed_r_runtime() runs; record whether it gets as far as
  # downloading or copying a runtime.
  calls_rec <- mockery::mock()
  record <- function(name, value = NULL) {
    force(value)
    function(...) {
      calls_rec(name)
      value
    }
  }
  local_mocked_bindings(
    resolve_runtime_version = function(...) "4.6.1",
    install_r_portable = record("install_r_portable", fs::path(tmp, "cached-r")),
    copy_dir_contents = record("copy_dir_contents")
  )

  # A config built in R skips read_config(), so a value that is neither true
  # nor false must still stop the build, and before the previous output is
  # deleted.
  expect_error(
    build_tauri_app(app_dir, out, app_type = "r-shiny",
                       runtime_strategy = "bundled", platform = "mac", arch = "arm64",
                       config = list(dependencies = list(r = list(prune = "maybe"))),
                       overwrite = TRUE, verbose = FALSE),
    "dependencies.r.prune",
    class = "shinytauri_invalid_flag"
  )
  calls <- vapply(mockery::mock_args(calls_rec), `[[`, character(1), 1)
  expect_equal(calls, character(0))
  expect_true(fs::file_exists(fs::path(out, "previous.txt")))
})

test_that("build_tauri_app falls back to the configured repositories without a dependency manifest", {
  skip_if_not_installed("mockery")
  tmp <- withr::local_tempdir()
  app_dir <- fs::path(tmp, "app"); fs::dir_create(app_dir)
  writeLines("library(shiny)", fs::path(app_dir, "app.R"))

  # The app holds no dependencies.json.
  local_fake_tauri_build()
  embed_rec <- mockery::mock()
  local_mocked_bindings(
    resolve_runtime_version = function(runtime, config, platform = NULL) "4.4.1",
    embed_r_runtime = function(output_dir, packages, repos, version, platform, arch,
                               verbose, prune, local_packages) {
      embed_rec(repos = repos)
      invisible(fs::path(output_dir, "runtime", "R"))
    }
  )

  config <- list(dependencies = list(r = list(repos = list("https://example.org/cran"))))
  build_tauri_app(app_dir, fs::path(tmp, "out1"), app_name = "test",
                  app_type = "r-shiny", runtime_strategy = "bundled",
                  platform = "mac", arch = "arm64", config = config,
                  verbose = FALSE)
  expect_equal(unlist(mockery::mock_args(embed_rec)[[1]]$repos), "https://example.org/cran")

  build_tauri_app(app_dir, fs::path(tmp, "out2"), app_name = "test",
                  app_type = "r-shiny", runtime_strategy = "bundled",
                  platform = "mac", arch = "arm64", verbose = FALSE)
  expect_equal(unlist(mockery::mock_args(embed_rec)[[2]]$repos), "https://cloud.r-project.org")
})

# --- build_tauri_app: links in the cached runtime and under resources ---

test_that("dead links in the cached runtime stop the build", {
  skip_on_os("windows")
  app <- local_stub_app()
  local_fake_tauri_build()
  local_no_r_lookup()
  rt <- withr::local_tempdir()
  embed <- mockery::mock()
  local_mocked_bindings(
    cached_runtime_dir = function(...) rt,
    embed_r_runtime = function(...) embed()
  )
  # As portable R's fontconfig links are on a Mac without CRAN's R.
  missing <- fs::path(withr::local_tempdir(), "conf.avail", "10-hinting.conf")
  file.symlink(missing, file.path(rt, "10-hinting.conf"))
  out <- file.path(withr::local_tempdir(), "out")
  build <- function() {
    build_tauri_app(app, out, runtime_strategy = "bundled", platform = "mac",
                    arch = "arm64", overwrite = TRUE, verbose = FALSE)
  }

  cnd <- expect_error(build(), class = "shinytauri_dead_runtime_link")
  msg <- conditionMessage(cnd$parent)
  expect_match(msg, "These links in the cached R runtime point to files that do not exist on this machine.",
               fixed = TRUE)
  expect_match(msg, "10-hinting.conf' -> ", fixed = TRUE)
  expect_match(msg, missing, fixed = TRUE)
  expect_match(msg, "Install R from CRAN (https://cloud.r-project.org/bin/macosx/) so they resolve, then build again.",
               fixed = TRUE)
  mockery::expect_called(embed, 0)

  for (i in 1:11) {
    file.symlink(paste0(missing, i), file.path(rt, paste0("more-", i, ".conf")))
  }
  cnd <- expect_error(build(), class = "shinytauri_dead_runtime_link")
  lines <- strsplit(cli::ansi_strip(conditionMessage(cnd$parent)), "\n")[[1]]
  expect_equal(sum(startsWith(lines, cli::symbol$cross)), 10)
  expect_match(conditionMessage(cnd$parent), "...and 2 more.", fixed = TRUE)

  # The CRAN line is for R on macOS only.
  cnd <- expect_error(check_runtime_links(rt, "python", "mac"), class = "shinytauri_dead_runtime_link")
  expect_match(conditionMessage(cnd), "in the cached Python runtime", fixed = TRUE)
  expect_no_match(conditionMessage(cnd), "CRAN", fixed = TRUE)
})

test_that("dead_links follows relative links and looks in dot folders", {
  skip_on_os("windows")
  dir <- withr::local_tempdir()
  writeLines("x", file.path(dir, "real"))
  dir.create(file.path(dir, "realdir"))
  dir.create(file.path(dir, ".hid"))
  file.symlink("real", file.path(dir, "good"))
  file.symlink("missing", file.path(dir, "bad"))
  file.symlink(file.path("..", "missing2"), file.path(dir, ".hid", "bad2"))
  file.symlink("realdir", file.path(dir, "dirlink"))

  dead <- dead_links(dir)
  expect_s3_class(dead, "data.frame")
  expect_setequal(basename(dead$link), c("bad", "bad2"))
  expect_setequal(dead$target, c("missing", file.path("..", "missing2")))
  withr::with_dir(withr::local_tempdir(), expect_equal(dead_links(dir), dead))
})

test_that("a link target with braces stays in the message", {
  skip_on_os("windows")
  dir <- withr::local_tempdir()
  file.symlink("{nope}", file.path(dir, "x"))
  cnd <- expect_error(check_runtime_links(dir, "r", "win"), class = "shinytauri_dead_runtime_link")
  expect_match(conditionMessage(cnd), "{nope}", fixed = TRUE)
})

test_that("a link to a folder under resources stops the build", {
  skip_on_os("windows")
  app <- local_stub_app()
  local_fake_tauri_build()
  local_no_r_lookup()
  target <- withr::local_tempdir()
  writeLines("x", file.path(target, "file"))
  link <- new.env()
  link$to <- target
  local_mocked_bindings(embed_r_runtime = function(output_dir, ...) {
    dest <- fs::path(output_dir, "runtime", "R")
    fs::dir_create(dest)
    file.symlink(link$to, fs::path(dest, "x"))
    invisible(dest)
  })
  out <- file.path(withr::local_tempdir(), "out")
  build <- function() {
    build_tauri_app(app, out, runtime_strategy = "bundled", platform = "mac",
                    arch = "arm64", overwrite = TRUE, verbose = FALSE)
  }

  cnd <- expect_error(build(), class = "shinytauri_resource_symlink")
  expect_match(conditionMessage(cnd$parent), "x' -> ", fixed = TRUE)
  expect_match(conditionMessage(cnd$parent), fs::path_tidy(target), fixed = TRUE)
  link$to <- file.path(target, "missing")
  expect_error(build(), class = "shinytauri_resource_symlink")
  link$to <- file.path(target, "file")
  expect_no_error(build())
})

# --- build_tauri_app: bundled Python ---

test_that("build_tauri_app embeds Python for a bundled py-shiny app", {
  app <- withr::local_tempdir()
  writeLines("from shiny import App", file.path(app, "app.py"))
  local_fake_tauri_build()
  embed <- mockery::mock()
  local_mocked_bindings(
    embed_python_runtime = function(output_dir, packages, index_urls, version,
                                    platform, arch, verbose = TRUE) {
      embed(output_dir = output_dir, packages = packages, index_urls = index_urls,
            version = version, platform = platform, arch = arch)
      invisible(fs::path(output_dir, "runtime", "Python"))
    }
  )
  manifest <- list(
    language = "python",
    packages = list("shiny", "pandas"),
    requirements = list("shiny>=1.0", "pandas==2.2.3"),
    index_urls = list("https://pypi.org/simple", "https://example.org/simple")
  )
  write_manifest <- function() {
    jsonlite::write_json(manifest, file.path(app, "dependencies.json"), auto_unbox = TRUE)
  }
  out <- file.path(withr::local_tempdir(), "out")
  build <- function() {
    build_tauri_app(app, out, app_type = "py-shiny", runtime_strategy = "bundled",
                    platform = "mac", arch = "arm64", overwrite = TRUE, verbose = FALSE)
  }

  write_manifest()
  build()
  args <- mockery::mock_args(embed)[[1]]
  expect_same_path(args$output_dir, fs::path(out, "resources"))
  expect_equal(args$packages, c("shiny>=1.0", "pandas==2.2.3"))
  expect_equal(args$index_urls, c("https://pypi.org/simple", "https://example.org/simple"))
  expect_equal(args$version, SHINYTAURI_DEFAULTS$runtime_versions$python$version)
  expect_equal(args$platform, "mac")
  expect_equal(args$arch, "arm64")

  manifest$requirements <- NULL
  write_manifest()
  build()
  expect_equal(mockery::mock_args(embed)[[2]]$packages, c("shiny", "pandas"))
})

test_that("a failed pip install stops a bundled build", {
  app <- withr::local_tempdir()
  writeLines("from shiny import App", file.path(app, "app.py"))
  rec <- local_fake_tauri_build()
  local_mocked_bindings(
    embed_python_runtime = function(output_dir, packages, index_urls, version,
                                    platform, arch, verbose = TRUE) {
      pip_stderr <- "boom {x}"
      cli::cli_warn(c("Failed to install some Python packages", "x" = "Error: {pip_stderr}"))
      invisible(fs::path(output_dir, "runtime", "Python"))
    }
  )
  out <- file.path(withr::local_tempdir(), "out")

  expect_no_warning(
    cnd <- expect_error(
      build_tauri_app(app, out, app_type = "py-shiny", runtime_strategy = "bundled",
                      platform = "mac", arch = "arm64", verbose = FALSE),
      class = "shinytauri_python_packages_failed"
    )
  )
  expect_match(conditionMessage(cnd$parent),
               "Failed to install some Python packages for the bundled runtime.", fixed = TRUE)
  expect_match(conditionMessage(cnd$parent), "boom {x}", fixed = TRUE)
  expect_length(Filter(function(c) c$args[[1]] == "build", rec$calls), 0)
})

test_that("the shared helper still warns with the text the build turns into an error", {
  code <- paste(deparse(body(embed_python_runtime)), collapse = "\n")
  expect_match(code, "Failed to install some Python packages", fixed = TRUE)
})
