test_that("resolve_runtime_version returns the newest R, and the pin for the others, when unset", {
  local_mocked_bindings(r_portable_latest_version = function(platform = NULL) "4.6.3")
  cfg <- list(dependencies = list())
  expect_equal(resolve_runtime_version("r", cfg), "4.6.3")
  expect_equal(resolve_runtime_version("python", cfg), SHINYTAURI_DEFAULTS$runtime_versions$python$version)
  expect_equal(resolve_runtime_version("tauri", cfg), "2.13.0")
  expect_error(resolve_runtime_version("electron", cfg))
})

test_that("resolve_runtime_version looks up the newest R when unset or 'latest'", {
  lookup <- mockery::mock("4.6.3", cycle = TRUE)
  local_mocked_bindings(r_portable_latest_version = lookup)

  expect_equal(resolve_runtime_version("r", list()), "4.6.3")
  expect_equal(
    resolve_runtime_version("r", list(dependencies = list(r = list(version = "latest"))),
                            platform = "win"),
    "4.6.3"
  )
  # The platform reaches the lookup.
  expect_equal(mockery::mock_args(lookup), list(list(NULL), list("win")))
})

test_that("resolve_runtime_version honors an explicit R version without a lookup", {
  local_mocked_bindings(r_portable_latest_version = function(...) stop("must not be called"))
  cfg <- list(dependencies = list(r = list(version = "4.5.3")))
  expect_equal(resolve_runtime_version("r", cfg), "4.5.3")
})

test_that("resolve_runtime_version 'latest' calls the live resolver for tauri", {
  skip_if_not_installed("mockery")
  cfg <- list(dependencies = list(tauri = list(version = "latest")))
  mockery::stub(resolve_runtime_version, "tauri_latest_version", function() "99.9.9")
  expect_equal(resolve_runtime_version("tauri", cfg), "99.9.9")
})

test_that("the maintained pins are the current ones", {
  pins <- SHINYTAURI_DEFAULTS$runtime_versions
  expect_equal(pins$r, "4.6.2")
  expect_equal(pins$python, list(version = "3.14.10", release = "20261124"))
  expect_equal(pins$tauri, "2.13.0")
  expect_equal(pins$rust, "1.100.1")
  toolchain <- SHINYTAURI_DEFAULTS$tauri_toolchain
  expect_equal(toolchain$cli, "2.13.0")
  expect_equal(toolchain$rustup, "1.29.3")
  expect_equal(RUST_MIN_VERSION, "1.94.0")
  expect_equal(TAURI_MAJOR, 2L)
  expect_equal(TAURI_SUPPORTED_MINORS, 3L)
})

# --- crates.io and the Tauri support check ---

test_that("crates_io_json identifies shinytauri to crates.io", {
  seen <- mockery::mock(0L)
  mockery::stub(crates_io_json, "utils::download.file",
                function(url, destfile, ..., headers = NULL) {
                  seen(url = url, headers = headers)
                  writeLines('{"crate": {"default_version": "2.13.0"}}', destfile)
                  0L
                })
  out <- crates_io_json("crates/tauri?include=default_version")
  expect_equal(out$crate$default_version, "2.13.0")
  call <- mockery::mock_args(seen)[[1]]
  expect_equal(call$url, "https://crates.io/api/v1/crates/tauri?include=default_version")
  expect_match(call$headers[["User-Agent"]],
               "^shinytauri/[0-9.]+ \\(https://github.com/coatless-rpkg/shinytauri\\)$")
})

test_that("crates_io_json stops with a classed error when the request fails", {
  mockery::stub(crates_io_json, "utils::download.file",
                function(...) stop("cannot open URL: HTTP status was '403 Forbidden'"))
  expect_error(crates_io_json("crates/tauri"), class = "shinytauri_crates_io_failed")
})

test_that("tauri_latest_version reads default_version", {
  local_mocked_bindings(crates_io_json = function(path) {
    expect_equal(path, "crates/tauri-cli?include=default_version")
    list(crate = list(default_version = "2.13.0"))
  })
  expect_equal(tauri_latest_version("tauri-cli"), "2.13.0")
})

test_that("tauri_latest_version reaches crates.io", {
  skip_on_cran()
  skip_if_offline("crates.io")
  expect_match(tauri_latest_version(), "^[0-9]+\\.[0-9]+\\.[0-9]+$")
})

tauri_config <- function(version) list(dependencies = list(tauri = list(version = version)))

test_that("a Tauri three or more minor versions behind the newest is a problem", {
  local_mocked_bindings(tauri_latest_version = function(crate = "tauri") "2.13.0")
  expect_equal(
    tauri_support_problem(tauri_config("2.10.4")),
    paste("Tauri 2.10.4 is 3 minor versions behind the newest Tauri, 2.13.",
          "Tauri has released fixes, security fixes included, only for its newest minor version.")
  )
  expect_null(tauri_support_problem(tauri_config("2.11.0")))
  expect_null(tauri_support_problem(tauri_config("2.13.0")))
  expect_null(tauri_support_problem(list()))
})

test_that("'latest', unreadable versions and a newest Tauri 3 are not problems", {
  local_mocked_bindings(tauri_latest_version = function(crate = "tauri") stop("must not be called"))
  expect_null(tauri_support_problem(tauri_config("latest")))
  expect_null(tauri_support_problem(tauri_config("lates")))
  local_mocked_bindings(tauri_latest_version = function(crate = "tauri") "3.0.0")
  expect_null(tauri_support_problem(tauri_config("2.1.0")))
})

test_that("a failed lookup is silent, even one that warns first", {
  local_mocked_bindings(tauri_latest_version = function(crate = "tauri") {
    warning("URL 'https://crates.io/api/v1/crates/tauri': status was 'Could not resolve host'")
    stop("cannot open URL")
  })
  expect_no_condition(res <- tauri_support_problem(tauri_config("2.1.0")))
  expect_null(res)
})

test_that("the lookup timeout is five seconds and is restored", {
  withr::local_options(timeout = 60)
  seen <- mockery::mock("2.13.0")
  local_mocked_bindings(tauri_latest_version = function(crate = "tauri") seen(getOption("timeout")))
  tauri_support_problem(tauri_config("2.1.0"))
  expect_equal(mockery::mock_args(seen)[[1]][[1]], 5)
  expect_equal(getOption("timeout"), 60)
})

test_that("the warning carries its class", {
  local_mocked_bindings(tauri_latest_version = function(crate = "tauri") "2.13.0")
  expect_warning(warn_if_tauri_unsupported(tauri_config("2.9.0")),
                 class = "shinytauri_tauri_unsupported")
  expect_no_warning(warn_if_tauri_unsupported(tauri_config("2.13.0")))
})

# --- The Tauri version a build uses ---

test_that("resolve_tauri_build_version uses the pin by default and checks a set version", {
  v <- function(x) list(dependencies = list(tauri = list(version = x)))
  expect_equal(resolve_tauri_build_version(list()), "2.13.0")
  expect_no_warning(expect_equal(resolve_tauri_build_version(v("2.13.0")), "2.13.0"), class = "shinytauri_tauri_cli_older")
  cnd <- expect_error(resolve_tauri_build_version(v("2.12.7")), class = "shinytauri_tauri_too_old")
  expect_match(conditionMessage(cnd), "2.13.0", fixed = TRUE)
  expect_error(resolve_tauri_build_version(v("2.13")), class = "shinytauri_invalid_tauri_version")
  expect_warning(expect_equal(resolve_tauri_build_version(v("2.14.0")), "2.14.0"), class = "shinytauri_tauri_cli_older")
})

test_that("latest asks crates.io and stops when it cannot answer", {
  latest <- list(dependencies = list(tauri = list(version = "latest")))
  local_mocked_bindings(crates_io_json = function(...) list(crate = list(default_version = "2.13.2")))
  expect_equal(resolve_tauri_build_version(latest), "2.13.2")
  local_mocked_bindings(crates_io_json = function(...) list(crate = list()))
  expect_error(tauri_latest_version(), class = "shinytauri_crates_io_failed")
  local_mocked_bindings(crates_io_json = function(...) stop("offline"))
  expect_error(resolve_tauri_build_version(latest), class = "shinytauri_crates_io_failed")
  local_mocked_bindings(tauri_latest_version = function(...) "3.0.0")
  expect_error(resolve_tauri_build_version(latest), class = "shinytauri_tauri_major_unsupported")
})

# --- The newest portable R ---

# The headers GitHub answers a request for the latest release of a repository
# with, its location header named `name`.
latest_release_headers <- function(name = "location") {
  c(
    "HTTP/2 302 \r\n",
    paste0(name, ": https://github.com/portable-r/portable-r-macos/releases/tag/v4.6.2\r\n"),
    "\r\n"
  )
}

test_that("github_latest_release_tag reads the tag the latest release redirects to", {
  seen <- mockery::mock(latest_release_headers())
  mockery::stub(github_latest_release_tag, "curlGetHeaders", seen)

  expect_equal(github_latest_release_tag("portable-r/portable-r-macos"), "v4.6.2")
  expect_equal(
    mockery::mock_args(seen)[[1]],
    list("https://github.com/portable-r/portable-r-macos/releases/latest",
         redirect = FALSE, timeout = 5)
  )
})

test_that("github_latest_release_tag matches the header name in any letter case", {
  for (name in c("Location", "LOCATION")) {
    lookup <- github_latest_release_tag
    mockery::stub(lookup, "curlGetHeaders", function(...) latest_release_headers(name))
    expect_equal(lookup("portable-r/portable-r-macos"), "v4.6.2")
  }
})

test_that("github_latest_release_tag gives NULL, silently, when it finds no tag", {
  answers <- list(
    throws = function(...) stop("Could not resolve host: github.com"),
    warns = function(...) {
      warning("Operation timed out")
      latest_release_headers()
    },
    no_header = function(...) c("HTTP/2 404 \r\n", "content-type: text/html\r\n", "\r\n"),
    no_release = function(...) c(
      "HTTP/2 302 \r\n",
      "location: https://github.com/portable-r/portable-r-macos/releases\r\n",
      "\r\n"
    )
  )
  for (answer in answers) {
    lookup <- github_latest_release_tag
    mockery::stub(lookup, "curlGetHeaders", answer)
    expect_no_condition(tag <- lookup("portable-r/portable-r-macos"))
    expect_null(tag)
  }
})

test_that("r_portable_latest_version gives the newest portable R for the platform", {
  lookup <- mockery::mock("v4.6.2", cycle = TRUE)
  local_mocked_bindings(github_latest_release_tag = lookup)

  expect_no_message(expect_equal(r_portable_latest_version("mac"), "4.6.2"))
  expect_no_message(expect_equal(r_portable_latest_version("win"), "4.6.2"))
  expect_equal(
    mockery::mock_args(lookup),
    list(list("portable-r/portable-r-macos"), list("portable-r/portable-r-windows"))
  )
})

test_that("r_portable_latest_version falls back to the pin, and says so once", {
  pin <- SHINYTAURI_DEFAULTS$runtime_versions$r
  for (tag in list(NULL, "not-a-version")) {
    local_mocked_bindings(github_latest_release_tag = function(...) tag)

    expect_message(r_portable_latest_version("mac"),
                   class = "shinytauri_r_version_fallback")
    messages <- capture_messages(version <- r_portable_latest_version("mac"))
    expect_equal(version, pin)
    expect_length(messages, 1)
    expect_match(messages, pin, fixed = TRUE)
  }
})

test_that("r_portable_latest_version asks r-hub for other platforms, with the same fallback", {
  local_mocked_bindings(
    github_latest_release_tag = function(...) stop("must not be called"),
    r_latest_version = function() "4.6.2"
  )
  expect_no_message(expect_equal(r_portable_latest_version("linux"), "4.6.2"))

  # readLines() warns before it fails.
  local_mocked_bindings(r_latest_version = function() {
    warning("cannot open URL 'https://api.r-hub.io/rversions/r-release'")
    cli::cli_abort("Failed to query latest R version")
  })
  expect_no_warning(
    expect_message(version <- r_portable_latest_version("linux"),
                   class = "shinytauri_r_version_fallback")
  )
  expect_equal(version, SHINYTAURI_DEFAULTS$runtime_versions$r)
})

test_that("the r-hub lookup has five seconds, and the timeout is restored", {
  withr::local_options(timeout = 60)
  seen <- mockery::mock("4.6.2")
  local_mocked_bindings(r_latest_version = function() seen(getOption("timeout")))

  r_portable_latest_version("linux")

  expect_equal(mockery::mock_args(seen)[[1]][[1]], 5)
  expect_equal(getOption("timeout"), 60)
})

# --- Exports look up the newest R once ---

# An R app in a temporary directory with the given build settings.
local_r_app <- function(build, env = parent.frame()) {
  appdir <- withr::local_tempdir(.local_envir = env)
  writeLines("library(shiny)\nshinyApp(fluidPage(), function(input, output) {})",
             fs::path(appdir, "app.R"))
  yaml::write_yaml(list(build = build), fs::path(appdir, "_shinytauri.yml"))
  appdir
}

# Build on a Mac for itself, without reading the app's packages.
local_mac_export <- function(env = parent.frame()) {
  local_no_tauri_lookup(env)
  testthat::local_mocked_bindings(
    detect_current_platform = function() "mac",
    detect_current_arch = function() "arm64",
    resolve_app_dependencies = function(...) NULL,
    validate_container_available = function(...) "docker",
    .env = env
  )
}

test_that("a bundled or container export looks up R once and builds with that version", {
  local_mac_export()
  # Let the export reach the build, which this development version stops
  # for both strategies.
  local_mocked_bindings(check_build_strategy = function(...) invisible(TRUE))
  for (strategy in c("bundled", "container")) {
    lookup <- mockery::mock("v4.6.2")
    build_rec <- mockery::mock(tempdir())
    local_mocked_bindings(github_latest_release_tag = lookup,
                          build_tauri_app = build_rec)

    export(local_r_app(list(runtime_strategy = strategy)), withr::local_tempdir(),
           overwrite = TRUE, verbose = FALSE)

    mockery::expect_called(lookup, 1)
    expect_equal(mockery::mock_args(lookup)[[1]][[1]], "portable-r/portable-r-macos")
    config <- mockery::mock_args(build_rec)[[1]]$config
    expect_equal(config$dependencies$r$version, "4.6.2")
  }
})

test_that("an auto-download export looks up R once and writes that version", {
  local_mac_export()
  lookup <- mockery::mock("v4.6.2")
  manifest_rec <- mockery::mock()
  local_mocked_bindings(github_latest_release_tag = lookup,
                        write_runtime_manifest = manifest_rec)

  export(local_r_app(list(runtime_strategy = "auto-download")), withr::local_tempdir(),
         build = FALSE, overwrite = TRUE, verbose = FALSE)

  mockery::expect_called(lookup, 1)
  # write_runtime_manifest(app_dir, app_type, platform, arch, config, ...)
  config <- mockery::mock_args(manifest_rec)[[1]][[5]]
  expect_equal(config$dependencies$r$version, "4.6.2")
})

test_that("a suite export looks up R once for its R apps", {
  local_mac_export()
  suite <- withr::local_tempdir()
  for (id in c("one", "two")) {
    fs::dir_create(fs::path(suite, "apps", id))
    writeLines("library(shiny)\nshinyApp(fluidPage(), function(input, output) {})",
               fs::path(suite, "apps", id, "app.R"))
  }
  yaml::write_yaml(list(
    build = list(type = "r-shiny", runtime_strategy = "bundled"),
    apps = list(
      list(id = "one", name = "One", path = "apps/one"),
      list(id = "two", name = "Two", path = "apps/two")
    )
  ), fs::path(suite, "_shinytauri.yml"))
  lookup <- mockery::mock("v4.6.2")
  build_rec <- mockery::mock(tempdir())
  local_mocked_bindings(github_latest_release_tag = lookup,
                        build_multi_app = build_rec)

  export(suite, withr::local_tempdir(), overwrite = TRUE, verbose = FALSE)

  mockery::expect_called(lookup, 1)
  config <- mockery::mock_args(build_rec)[[1]]$config
  expect_equal(config$dependencies$r$version, "4.6.2")
})

test_that("a shinylive export or a system R export does not look up R", {
  local_mac_export()
  lookup <- mockery::mock("v4.6.2", cycle = TRUE)
  local_mocked_bindings(
    github_latest_release_tag = lookup,
    r_latest_version = lookup,
    convert_app_to_shinylive = function(appdir, destdir, ...) {
      fs::path(destdir, "shinylive-app")
    },
    build_tauri_app = function(...) tempdir()
  )

  for (strategy in c("shinylive", "system")) {
    export(local_r_app(list(runtime_strategy = strategy)), withr::local_tempdir(),
           overwrite = TRUE, verbose = FALSE)
  }
  mockery::expect_called(lookup, 0)
})
