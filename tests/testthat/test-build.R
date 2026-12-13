# build_tauri_app() with cargo-tauri replaced by local_fake_tauri_build().

test_that("build_tauri_app builds the bundles and copies only them into dist", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  rec <- local_fake_tauri_build()
  res <- build_tauri_app(app, out, app_name = "Demo App", runtime_strategy = "system", verbose = FALSE)
  expect_same_path(res, out)
  expect_setequal(list.files(file.path(out, "dist")), c("Demo App.app", "Demo App_1.0.0_aarch64.dmg"))
  build <- Filter(function(c) c$args[[1]] == "build", rec$calls)[[1]]
  expect_equal(build$args, c("build", "--ci", "--target", "aarch64-apple-darwin", "--bundles", "app,dmg", "--", "--locked"))
  expect_same_path(build$env[["CARGO_TARGET_DIR"]], cargo_target_dir("2.13.0", "aarch64-apple-darwin"))
  expect_equal(jsonlite::read_json(file.path(out, "src-tauri", "shinytauri-build.json")), list(rust_version = NULL))
})

test_that("the bundle build runs with CI=true, so the disk image never asks Finder", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  rec <- local_fake_tauri_build()
  build_tauri_app(app, out, runtime_strategy = "system", verbose = FALSE)
  build <- Filter(function(c) c$args[[1]] == "build", rec$calls)[[1]]
  expect_equal(build$env[[1]], "current")
  expect_equal(build$env[["CI"]], "true")
})

test_that("build_tauri_app checks its arguments before anything is written", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build()
  expect_error(build_tauri_app(app, out, runtime_strategy = "portable", verbose = FALSE),
               "Invalid runtime strategy")
  expect_error(
    build_tauri_app(app, out, verbose = FALSE,
                    config = list(updates = list(enabled = TRUE, provider = "s3"))),
    class = "shinytauri_unsupported_update_provider"
  )
  expect_false(dir.exists(out))
})

test_that("the toolchain is checked before anything is written", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build()
  local_mocked_bindings(validate_rust_toolchain = function(...) cli::cli_abort("no rust", class = "shinytauri_rust_not_found"))
  expect_error(build_tauri_app(app, out, verbose = FALSE), class = "shinytauri_rust_not_found")
  expect_false(dir.exists(out))
})

test_that("a target for another system stops before the toolchain is checked", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build(platform = "mac")
  expect_error(build_tauri_app(app, out, platform = "win", verbose = FALSE), class = "shinytauri_cross_build")
})

test_that("every strategy builds", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  py_app <- withr::local_tempdir()
  writeLines("from shiny import App", file.path(py_app, "app.py"))
  local_fake_tauri_build()
  local_no_r_lookup()
  local_mocked_bindings(embed_r_runtime = function(...) invisible(NULL),
                        embed_python_runtime = function(...) invisible(NULL))
  local_mocked_bindings(query_sysreqs = function(...) character(0))
  build <- function(...) build_tauri_app(app, out, overwrite = TRUE, verbose = FALSE, ...)
  for (s in c("bundled", "auto-download", "container")) {
    expect_no_error(build(runtime_strategy = s))
  }
  for (s in c("system", "bundled", "auto-download", "container")) {
    expect_no_error(build_tauri_app(py_app, out, app_type = "py-shiny", runtime_strategy = s,
                                    overwrite = TRUE, verbose = FALSE))
  }
  # The last build was the py-shiny container one.
  dockerfile <- readLines(file.path(out, "resources", "dockerfiles", "Dockerfile"))
  expect_true(any(grepl("python", dockerfile, ignore.case = TRUE)))
})

test_that("a container build writes the Dockerfile and the settings", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  writeLines('{"language": "r", "packages": ["shiny", "ggplot2"]}',
             file.path(app, "dependencies.json"))
  local_fake_tauri_build()
  local_no_r_lookup()
  local_mocked_bindings(query_sysreqs = function(...) character(0))

  build_tauri_app(app, out, runtime_strategy = "container", verbose = FALSE)

  dockerfiles <- file.path(out, "resources", "dockerfiles")
  expect_true(file.exists(file.path(dockerfiles, "Dockerfile")))
  expect_true(file.exists(file.path(dockerfiles, "entrypoint.sh")))
  lines <- readLines(file.path(dockerfiles, "Dockerfile"))
  expect_true(any(grepl("ggplot2", lines)))
  expect_equal(
    lines[[length(lines)]],
    paste("# shinytauri: entrypoint.sh sha256",
          unname(tools::sha256sum(file.path(dockerfiles, "entrypoint.sh"))))
  )
  settings <- jsonlite::read_json(file.path(out, "resources", "shinytauri.json"))
  expect_equal(settings$backend, "container")
  expect_equal(settings$backend_config$container_engine, "docker")
  expect_true(settings$backend_config$pull_on_start)
})

# The image label covers only these two files.
test_that("a container build writes only the Dockerfile and its entrypoint", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  writeLines('{"language": "r", "packages": ["shiny", "ggplot2"]}',
             file.path(app, "dependencies.json"))
  local_fake_tauri_build()
  local_no_r_lookup()
  local_mocked_bindings(query_sysreqs = function(...) character(0))

  build_tauri_app(app, out, runtime_strategy = "container", verbose = FALSE)

  dockerfiles <- file.path(out, "resources", "dockerfiles")
  expect_equal(sort(list.files(dockerfiles, all.files = TRUE, no.. = TRUE)),
               c("Dockerfile", "entrypoint.sh"))
})

test_that("a container build stops on an unsafe volume", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  writeLines('{"language": "r", "packages": ["shiny", "ggplot2"]}',
             file.path(app, "dependencies.json"))
  local_fake_tauri_build()
  local_no_r_lookup()
  local_mocked_bindings(query_sysreqs = function(...) character(0))
  config <- validate_config(merge_config_deep(
    default_config(),
    list(container = list(volumes = list("/etc" = "/data")))
  ))

  expect_error(
    build_tauri_app(app, out, runtime_strategy = "container", config = config,
                    verbose = FALSE),
    class = "shinytauri_unsafe_container_volume"
  )
  expect_false(dir.exists(file.path(out, "src-tauri")))
})

test_that("R apps cannot use bundled or auto-download on Linux", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  rec <- local_fake_tauri_build(platform = "linux", arch = "x64")
  for (s in c("bundled", "auto-download")) {
    cnd <- expect_error(build_tauri_app(app, out, runtime_strategy = s, verbose = FALSE),
                        class = "shinytauri_r_runtime_unsupported")
    expect_match(conditionMessage(cnd), paste0("R apps cannot use the ", s, " strategy on Linux"),
                 fixed = TRUE)
  }
  expect_length(rec$calls, 0)
  expect_false(dir.exists(out))
})

test_that("a py-shiny shinylive site builds", {
  site <- withr::local_tempdir(); out <- file.path(withr::local_tempdir(), "tauri-app")
  writeLines("<html></html>", file.path(site, "index.html"))
  local_fake_tauri_build()
  expect_no_error(build_tauri_app(site, out, app_type = "py-shiny", runtime_strategy = "shinylive",
                                  verbose = FALSE))
  settings <- jsonlite::read_json(file.path(out, "resources", "shinytauri.json"))
  expect_equal(settings$backend, "shinylive")
})

test_that("export stops a Linux R auto-download before preparing files", {
  local_no_tauri_lookup()
  # Keep the test offline even if the stop comes too late.
  local_no_r_lookup()
  local_no_repo_check()
  app <- local_stub_app(); destdir <- file.path(withr::local_tempdir(), "export")
  expect_error(
    export(app, destdir, runtime_strategy = "auto-download", platform = "linux",
           build = FALSE, verbose = FALSE),
    class = "shinytauri_r_runtime_unsupported"
  )
  expect_false(dir.exists(file.path(destdir, "shiny-app")))
})

test_that("a second app built into the same target folder gets only its own bundles", {
  app <- local_stub_app()
  local_fake_tauri_build()
  out_a <- file.path(withr::local_tempdir(), "alpha")
  out_b <- file.path(withr::local_tempdir(), "beta")
  build_tauri_app(app, out_a, app_name = "Alpha", runtime_strategy = "system", verbose = FALSE)
  build_tauri_app(app, out_b, app_name = "Beta", runtime_strategy = "system", verbose = FALSE)
  expect_true(all(startsWith(list.files(file.path(out_b, "dist")), "Beta")))
})

test_that("another Tauri version builds without the lock in its own target folder", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  rec <- local_fake_tauri_build()
  config <- list(dependencies = list(tauri = list(version = "2.13.1")))
  expect_no_warning(build_tauri_app(app, out, runtime_strategy = "system", config = config, verbose = FALSE),
                    class = "shinytauri_tauri_cli_older")
  build <- Filter(function(c) c$args[[1]] == "build", rec$calls)[[1]]
  expect_false("--locked" %in% build$args)
  expect_same_path(build$env[["CARGO_TARGET_DIR"]], cargo_target_dir("2.13.1", "aarch64-apple-darwin"))
  expect_false(file.exists(file.path(out, "src-tauri", "Cargo.lock")))
})

test_that("each architecture gets its own build and its own dist folder", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  rec <- local_fake_tauri_build()
  build_tauri_app(app, out, app_name = "Demo App", arch = c("arm64", "x64"), runtime_strategy = "system", verbose = FALSE)
  builds <- Filter(function(c) c$args[[1]] == "build", rec$calls)
  expect_equal(vapply(builds, function(c) c$args[[4]], ""), c("aarch64-apple-darwin", "x86_64-apple-darwin"))
  expect_setequal(list.files(file.path(out, "dist", "x86_64-apple-darwin")), c("Demo App.app", "Demo App_1.0.0_x64.dmg"))
  expect_setequal(list.files(file.path(out, "dist", "aarch64-apple-darwin")), c("Demo App.app", "Demo App_1.0.0_aarch64.dmg"))
})

test_that("the resource copy is cleared before and after the build", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  rec <- local_fake_tauri_build()
  triple <- "aarch64-apple-darwin"
  copy <- file.path(cargo_target_dir("2.13.0", triple), triple, "release", "resources")
  write_old_copy <- function() {
    dir.create(copy, recursive = TRUE, showWarnings = FALSE)
    writeLines("old", file.path(copy, "old"))
  }

  write_old_copy()
  build_tauri_app(app, out, runtime_strategy = "system", verbose = FALSE)
  expect_equal(rec$resource_copy_found, FALSE)
  expect_false(dir.exists(copy))

  local_mocked_bindings(run_tauri_cli = function(cli, args, ...) {
    if (args[[1]] == "build") {
      write_old_copy()
      cli::cli_abort("boom", class = "shinytauri_tauri_cli_failed")
    }
  })
  cnd <- expect_error(build_tauri_app(app, out, runtime_strategy = "system", overwrite = TRUE, verbose = FALSE),
                      class = "shinytauri_build_failed")
  # The cause is the mocked build's own error, so the copy it wrote was there
  # to be cleared.
  expect_s3_class(cnd$parent, "shinytauri_tauri_cli_failed")
  expect_match(conditionMessage(cnd$parent), "boom", fixed = TRUE)
  expect_false(dir.exists(copy))
})

test_that("a copy that cannot be deleted after a good build warns, and the build stands", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build()
  stuck <- local_stuck_resource_copy()
  triple <- "aarch64-apple-darwin"
  copy <- file.path(cargo_target_dir("2.13.0", triple), triple, "release", "resources")

  res <- stuck$keep_left(
    build_tauri_app(app, out, app_name = "Demo App", runtime_strategy = "system", verbose = FALSE)
  )
  expect_same_path(res, out)
  expect_setequal(list.files(file.path(out, "dist")), c("Demo App.app", "Demo App_1.0.0_aarch64.dmg"))
  expect_length(stuck$left, 1)
  w <- stuck$left[[1]]
  expect_same_path(w$path, copy)
  expect_match(conditionMessage(w), "Could not delete the copy of the app's resources in", fixed = TRUE)
  expect_match(conditionMessage(w$parent), "being used by another process", fixed = TRUE)
  expect_true(dir.exists(copy))
})

test_that("a copy that cannot be deleted after a failed build keeps the build's error", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build()
  local_mocked_bindings(run_tauri_cli = function(cli, args, project_dir, env = "current", ...) {
    if (args[[1]] == "build") {
      copy <- file.path(env[["CARGO_TARGET_DIR"]], args[[which(args == "--target") + 1L]],
                        "release", "resources")
      dir.create(copy, recursive = TRUE, showWarnings = FALSE)
      writeLines("new", file.path(copy, "shinytauri.json"))
      cli::cli_abort("cargo build failed", class = "shinytauri_tauri_cli_failed")
    }
  })
  stuck <- local_stuck_resource_copy()

  cnd <- expect_error(
    stuck$keep_left(build_tauri_app(app, out, runtime_strategy = "system", verbose = FALSE)),
    class = "shinytauri_build_failed"
  )
  expect_s3_class(cnd$parent, "shinytauri_tauri_cli_failed")
  expect_match(conditionMessage(cnd$parent), "cargo build failed", fixed = TRUE)
  expect_length(stuck$left, 1)
  expect_s3_class(stuck$left[[1]], "shinytauri_resource_copy_left")
})

test_that("an old copy that cannot be deleted before the build only warns", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  rec <- local_fake_tauri_build()
  triple <- "aarch64-apple-darwin"
  copy <- file.path(cargo_target_dir("2.13.0", triple), triple, "release", "resources")
  dir.create(copy, recursive = TRUE, showWarnings = FALSE)
  writeLines("old", file.path(copy, "old"))
  stuck <- local_stuck_resource_copy()

  res <- stuck$keep_left(build_tauri_app(app, out, runtime_strategy = "system", verbose = FALSE))
  expect_same_path(res, out)
  expect_equal(rec$resource_copy_found, TRUE)
  # One warning before the build and one after it.
  expect_length(stuck$left, 2)
})

test_that("the runtime download gets at least an hour, and R's timeout is put back", {
  seen <- new.env()
  local_mocked_bindings(
    install_r_portable = function(...) {
      seen$r <- getOption("timeout")
      "/cache/R"
    },
    install_python_standalone = function(...) {
      seen$py <- getOption("timeout")
      "/cache/Python"
    }
  )
  withr::local_options(timeout = 60)
  expect_equal(cached_runtime_dir("r", "4.6.2", "mac", "arm64", verbose = FALSE), "/cache/R")
  expect_equal(seen$r, 3600)
  expect_equal(getOption("timeout"), 60)

  # A longer limit the user set is kept.
  withr::local_options(timeout = 7200)
  cached_runtime_dir("python", "3.14.10", "mac", "arm64", verbose = FALSE)
  expect_equal(seen$py, 7200)
  expect_equal(getOption("timeout"), 7200)

  # A failed download puts it back too.
  withr::local_options(timeout = 60)
  local_mocked_bindings(install_r_portable = function(...) stop("offline"))
  expect_error(cached_runtime_dir("r", "4.6.2", "mac", "arm64", verbose = FALSE), "offline")
  expect_equal(getOption("timeout"), 60)
})

test_that("a build that leaves no bundle stops", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build(bundles = FALSE)
  expect_error(build_tauri_app(app, out, runtime_strategy = "system", verbose = FALSE), class = "shinytauri_build_output_missing")
})

test_that("sign and updates warn that they are not supported yet", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build()
  expect_warning(build_tauri_app(app, out, runtime_strategy = "system", sign = TRUE, overwrite = TRUE, verbose = FALSE),
                 class = "shinytauri_sign_not_implemented")
  expect_warning(build_tauri_app(app, out, runtime_strategy = "system", overwrite = TRUE, verbose = FALSE,
                                 config = list(updates = list(enabled = TRUE))),
                 class = "shinytauri_updates_not_implemented")
})

test_that("a failed CLI run is reported with its cause", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build()
  local_mocked_bindings(run_tauri_cli = function(cli, args, ...) {
    if (args[[1]] == "build") cli::cli_abort("boom", class = "shinytauri_tauri_cli_failed")
  })
  cnd <- expect_error(build_tauri_app(app, out, runtime_strategy = "system", verbose = FALSE), "Failed to build Tauri application")
  expect_s3_class(cnd, "shinytauri_build_failed")
  expect_s3_class(cnd$parent, "shinytauri_tauri_cli_failed")
})

test_that("build_for_platforms builds a prepared project into dist/", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build()
  setup_tauri_project(out, verbose = FALSE)
  copy_app_files(app, out, "r-shiny", runtime_strategy = "system", verbose = FALSE)
  process_templates(out, "Demo App", "r-shiny", runtime_strategy = "system",
                    platform = "mac", verbose = FALSE)

  dist <- build_for_platforms(out, "mac", "arm64", verbose = FALSE,
                              identity = tauri_identity(NULL, "Demo App"),
                              cli = "/fake/cargo-tauri")

  expect_same_path(dist, file.path(out, "dist"))
  expect_setequal(list.files(dist), c("Demo App.app", "Demo App_1.0.0_aarch64.dmg"))
  expect_true(file.exists(file.path(out, "src-tauri", "shinytauri-build.json")))
})

test_that("a failing build is wrapped once", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build()
  local_mocked_bindings(tauri_build_bundles = function(...) stop("boom"))

  err <- expect_error(
    build_tauri_app(app, out, app_name = "Demo App", runtime_strategy = "system", verbose = FALSE),
    class = "shinytauri_build_failed"
  )
  expect_false(inherits(err$parent, "shinytauri_build_failed"))
  msg <- rlang::cnd_message(err)
  expect_equal(lengths(regmatches(msg, gregexpr("Failed to build Tauri application", msg, fixed = TRUE))), 1L)
  expect_match(msg, "boom", fixed = TRUE)
})

test_that("an existing output folder stops the build without overwrite", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build()
  dir.create(out)
  expect_error(build_tauri_app(app, out, runtime_strategy = "system", verbose = FALSE),
               "Output directory already exists", class = "shinytauri_output_exists")
})

test_that("check_output_dir keeps an existing folder without overwrite", {
  out <- file.path(withr::local_tempdir(), "tauri-app")
  build <- function() check_output_dir(out, overwrite = FALSE, verbose = FALSE)
  expect_no_error(build())
  expect_false(dir.exists(out))

  dir.create(out)
  writeLines("keep", file.path(out, "keep.txt"))
  err <- expect_error(build(), "Output directory already exists",
                      class = "shinytauri_output_exists")
  expect_identical(err$call, quote(build()))
  expect_true(file.exists(file.path(out, "keep.txt")))
})

test_that("check_output_dir deletes an existing folder with overwrite", {
  out <- file.path(withr::local_tempdir(), "tauri-app")
  dir.create(out)
  writeLines("old", file.path(out, "old.txt"))
  expect_message(check_output_dir(out, overwrite = TRUE, verbose = TRUE),
                 "Overwriting existing directory")
  expect_false(dir.exists(out))
})

test_that("tauri_front_steps gives the targets, identity, config and CLI", {
  local_host("mac")
  local_suite_build_ok()
  config <- list(app = list(slug = "demo", author = "Ada Lovelace <ada@example.org>"))

  front <- tauri_front_steps(c("mac", "mac"), "arm64", config, "Demo App", verbose = FALSE)

  expect_named(front, c("platform", "identity", "config", "cli"))
  expect_equal(front$platform, "mac")
  expect_equal(front$identity, tauri_identity(config, "Demo App"))
  expect_equal(front$config$app$author, normalize_app_author(config$app$author))
  expect_equal(front$cli, "/fake/cargo-tauri")
})

test_that("tauri_front_steps checks the container settings only when asked", {
  local_host("mac")
  local_suite_build_ok()
  config <- list(container = list(volumes = list("/etc" = "/data")))
  build <- function(container) {
    tauri_front_steps("mac", "arm64", config, "Demo App", container = container,
                      verbose = FALSE)
  }

  expect_no_error(build(FALSE))
  err <- expect_error(build(TRUE), class = "shinytauri_unsafe_container_volume")
  expect_identical(err$call, quote(build(TRUE)))
})

test_that("tauri_front_steps names its caller for a target on another system", {
  local_host("mac")
  local_suite_build_ok()
  build <- function() tauri_front_steps("win", "arm64", NULL, "Demo App", verbose = FALSE)
  err <- expect_error(build(), class = "shinytauri_cross_build")
  expect_identical(err$call, quote(build()))
})

test_that("a malformed app.author in a config passed straight in warns once", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build()
  seen <- mockery::mock()
  withCallingHandlers(
    build_tauri_app(app, out, runtime_strategy = "system", verbose = FALSE,
                    config = list(app = list(author = 1))),
    warning = function(w) {
      seen(conditionMessage(w))
      invokeRestart("muffleWarning")
    }
  )
  mockery::expect_called(seen, 1)
  expect_match(mockery::mock_args(seen)[[1]][[1]], "app.author", fixed = TRUE)
})
