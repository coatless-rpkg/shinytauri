# run_tauri_app(update_version = ): a local feed that offers a newer version
# for as long as the app runs.
# The tests that open the feed's port on this machine are skipped on CRAN.

# A project built with updates on, and no server or cargo.
local_update_project <- function(config = update_settings(), env = parent.frame()) {
  local_update_key(env = env)
  local_fake_tauri_build(env = env)
  local_fake_signer(env = env)
  out <- file.path(withr::local_tempdir(.local_envir = env), "tauri-app")
  build_tauri_app(local_stub_app(env = env), out, runtime_strategy = "system", config = config,
                  verbose = FALSE)
  out
}

# Replace the app with `app`, a function of its environment, and record what it
# saw. The feed's folder and address are then in `seen`.
local_fake_app <- function(app = function(env) list(status = 0L), env = parent.frame()) {
  withr::local_envvar(NO_PROXY = "127.0.0.1", no_proxy = "127.0.0.1", .local_envir = env)
  seen <- new.env()
  start <- start_update_feed
  testthat::local_mocked_bindings(
    start_update_feed = function(version) {
      assign("feed", start(version), envir = seen)
      seen$feed
    },
    .env = env
  )
  testthat::local_mocked_bindings(
    run = function(command, args = character(), ..., env = NULL) {
      assign("env", env, envir = seen)
      app(env)
    },
    .package = "processx", .env = env
  )
  seen
}

expect_feed_gone <- function(seen) {
  expect_false(seen$feed$server$isRunning())
  expect_false(dir.exists(seen$feed$dir))
}

read_feed <- function(url) {
  jsonlite::fromJSON(paste(readLines(url, warn = FALSE), collapse = "\n"), simplifyVector = FALSE)
}

test_that("update_version serves a feed for the run and cleans up after it", {
  skip_if_not_installed("httpuv")
  skip_on_cran()
  out <- local_update_project()
  before <- list.files(out, recursive = TRUE, all.files = TRUE)
  seen <- local_fake_app(function(env) {
    feed <- read_feed(env[["SHINYTAURI_UPDATE_FEED"]])
    expect_equal(feed$version, "2.0.0")
    expect_setequal(names(feed$platforms), c("darwin-aarch64", "darwin-x86_64",
                                             "windows-aarch64", "windows-x86_64",
                                             "linux-aarch64", "linux-x86_64"))
    # Nothing can be installed from a rehearsal.
    expect_warning(expect_error(readLines(feed$platforms[[1]]$url)), "404")
    list(status = 0L)
  })
  expect_identical(run_tauri_app(out, verbose = FALSE, update_version = "2.0.0"), out)
  expect_match(seen$env[["SHINYTAURI_UPDATE_FEED"]], "^http://127\\.0\\.0\\.1:[0-9]+/latest\\.json$")
  expect_feed_gone(seen)
  expect_equal(list.files(out, recursive = TRUE, all.files = TRUE), before)
})

test_that("a plain run has no feed", {
  out <- local_update_project()
  seen <- local_fake_app()
  run_tauri_app(out, verbose = FALSE)
  expect_null(seen$feed)
  expect_false("SHINYTAURI_UPDATE_FEED" %in% names(seen$env))
})

test_that("the feed is gone after Ctrl+C, a failed app and an error", {
  skip_if_not_installed("httpuv")
  skip_on_cran()
  out <- local_update_project()
  seen <- local_fake_app(function(env) rlang::interrupt())
  tryCatch(run_tauri_app(out, verbose = FALSE, update_version = "2.0.0"),
           interrupt = function(cnd) NULL)
  expect_feed_gone(seen)

  seen <- local_fake_app(function(env) list(status = 3L, stderr = ""))
  expect_error(run_tauri_app(out, verbose = FALSE, update_version = "2.0.0"),
               class = "shinytauri_app_failed")
  expect_feed_gone(seen)

  seen <- local_fake_app(function(env) stop("no such program"))
  expect_error(run_tauri_app(out, verbose = FALSE, update_version = "2.0.0"), "no such program")
  expect_feed_gone(seen)
})

test_that("update_version needs a project built with updates", {
  local_fake_tauri_build()
  plain <- file.path(withr::local_tempdir(), "tauri-app")
  build_tauri_app(local_stub_app(), plain, runtime_strategy = "system", verbose = FALSE)
  # Nothing is built for a run that cannot work.
  local_mocked_bindings(tauri_app_command = function(...) stop("too late"))
  err <- expect_error(run_tauri_app(plain, verbose = FALSE, update_version = "2.0.0"),
                      class = "shinytauri_updates_not_exported")
  expect_match(conditionMessage(err), "enable_auto_updates", fixed = TRUE)
  expect_match(conditionMessage(err), "export", fixed = TRUE)

  # The app reads the settings from two files, and has no updates without one.
  out <- local_update_project()
  local_mocked_bindings(tauri_app_command = function(...) stop("too late"))
  path <- file.path(out, "resources", "shinytauri.json")
  settings <- jsonlite::read_json(path)
  settings$updates <- NULL
  jsonlite::write_json(settings, path, auto_unbox = TRUE)
  expect_error(run_tauri_app(out, verbose = FALSE, update_version = "2.0.0"),
               class = "shinytauri_updates_not_exported")
})

test_that("update_version must be major.minor.patch", {
  out <- local_update_project()
  local_mocked_bindings(tauri_app_command = function(...) stop("too late"))
  for (bad in list("2.0", "v2.0.0", "2.0.0-beta", 2, c("2.0.0", "3.0.0"), NA, NA_character_,
                   "2.0.0\n", "", TRUE, list("2.0.0"), "٢.0.0", "02.0.0")) {
    expect_error(run_tauri_app(out, verbose = FALSE, update_version = bad),
                 class = "shinytauri_invalid_update_version")
  }
})

test_that("update_version must be newer than the app", {
  skip_if_not_installed("httpuv")
  out <- local_update_project(c(update_settings(), list(app = list(version = "1.10.2"))))
  local_mocked_bindings(tauri_app_command = function(...) stop("too late"))
  for (old in c("1.10.2", "1.10.1", "1.9.9", "0.99.99")) {
    err <- expect_error(run_tauri_app(out, verbose = FALSE, update_version = old),
                        class = "shinytauri_invalid_update_version")
    expect_match(conditionMessage(err), "1.10.2", fixed = TRUE)
  }
  for (new in c("1.10.3", "1.11.0", "2.0.0")) {
    expect_no_error(check_update_rehearsal(out, new))
  }
  # As the updater orders them: a release is newer than its prereleases, and no
  # newer than itself with build metadata.
  expect_true(is_newer_version("1.2.0", "1.2.0-beta.1"))
  expect_false(is_newer_version("1.2.0", "1.2.0+5"))
  expect_false(is_newer_version("1.2.0", "1.2.0+a-b"))
  expect_false(is_newer_version("1.2.0", "1.2.1-beta.1"))
})

test_that("update_version says when httpuv is missing", {
  out <- local_update_project()
  mockery::stub(check_update_rehearsal, "requireNamespace", FALSE)
  expect_error(check_update_rehearsal(out, "2.0.0"), class = "shinytauri_httpuv_missing")
})

test_that("a verbose run names the version and the feed's address", {
  skip_if_not_installed("httpuv")
  skip_on_cran()
  out <- local_update_project()
  seen <- local_fake_app()
  texts <- paste(capture_messages(run_tauri_app(out, update_version = "2.0.0")), collapse = "")
  expect_match(texts, "version \"2.0.0\" from a local update feed", fixed = TRUE)
  expect_match(texts, seen$feed$url, fixed = TRUE)
})

test_that("the feed answers while R waits for another program", {
  skip_if_not_installed("httpuv")
  skip_on_cran()
  feed <- start_update_feed("2.0.0")
  withr::defer(stop_update_feed(feed))
  code <- sprintf("cat(readLines('%s', warn = FALSE))", feed$url)
  result <- processx::run(file.path(R.home("bin"), "Rscript"), c("--vanilla", "-e", code),
                          env = c("current", NO_PROXY = "127.0.0.1", no_proxy = "127.0.0.1"),
                          timeout = 60)
  expect_equal(jsonlite::fromJSON(result$stdout)$version, "2.0.0")
})

test_that("the feed serves its one file, to its own address only", {
  skip_if_not_installed("httpuv")
  skip_on_cran()
  withr::local_envvar(NO_PROXY = "127.0.0.1", no_proxy = "127.0.0.1")
  feed <- start_update_feed("2.0.0")
  withr::defer(stop_update_feed(feed))
  headers <- curlGetHeaders(feed$url)
  expect_equal(attr(headers, "status"), 200L)
  expect_match(headers, "Cache-Control: no-store", fixed = TRUE, all = FALSE)
  folder <- sub("latest.json", "", feed$url, fixed = TRUE)
  status <- function(path) attr(curlGetHeaders(paste0(folder, path)), "status")
  expect_equal(status(""), 404L)
  expect_equal(status("other"), 404L)
  expect_gte(status("%2e%2e/%2e%2e/etc/hosts"), 400L)
  # A page on another site that gets this address by a DNS trick sends its
  # own name.
  con <- url(feed$url, headers = c(Host = "evil.example"))
  withr::defer(close(con))
  expect_warning(expect_error(readLines(con)), "403")
})

test_that("stopping a feed twice or with a failure never stops R", {
  skip_if_not_installed("httpuv")
  skip_on_cran()
  expect_no_error(stop_update_feed(NULL))
  feed <- start_update_feed("2.0.0")
  local({
    local_mocked_bindings(stopServer = function(server) stop("stuck"), .package = "httpuv")
    expect_message(stop_update_feed(feed), "stuck")
  })
  expect_false(dir.exists(feed$dir))
  expect_no_error(stop_update_feed(feed))
  expect_no_error(stop_update_feed(feed))
  expect_false(feed$server$isRunning())
})

test_that("a feed that cannot start leaves nothing behind", {
  skip_if_not_installed("httpuv")
  skip_on_cran()
  left <- function() list.files(tempdir(), "^shinytauri-update-feed-")
  before <- left()
  local_mocked_bindings(startServer = function(...) stop("port in use"), .package = "httpuv")
  expect_error(start_update_feed("2.0.0"), class = "shinytauri_update_feed_failed")
  expect_equal(left(), before)
})
