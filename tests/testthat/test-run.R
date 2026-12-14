# run_tauri_app() on projects built with cargo-tauri replaced by
# local_fake_tauri_build(), and the app's own run replaced by a mock.

test_that("run_tauri_app builds without bundles and runs the binary with the project's resources", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  rec <- local_fake_tauri_build()
  build_tauri_app(app, out, app_name = "Demo App", runtime_strategy = "system", verbose = FALSE)
  run <- mockery::mock(list(status = 0L))
  mockery::stub(run_tauri_app, "processx::run", run)
  run_tauri_app(out, verbose = FALSE)
  last <- rec$calls[[length(rec$calls)]]
  expect_equal(last$args, c("build", "--no-bundle", "--ci", "--target", "aarch64-apple-darwin",
                            "--features", "devtools", "--", "--locked"))
  args <- mockery::mock_args(run)[[1]]
  expect_same_path(args[[1]], file.path(cargo_target_dir("2.13.0", "aarch64-apple-darwin"), "aarch64-apple-darwin", "release", "demo-app"))
  expect_same_path(args$env[["SHINYTAURI_RESOURCES"]], file.path(out, "resources"))
  expect_equal(args$env[["SHINYTAURI_DEVTOOLS"]], "1")
  expect_true(args$cleanup_tree)
})

test_that("open_devtools = FALSE builds without DevTools", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  rec <- local_fake_tauri_build()
  build_tauri_app(app, out, runtime_strategy = "system", verbose = FALSE)
  run <- mockery::mock(list(status = 0L))
  mockery::stub(run_tauri_app, "processx::run", run)
  run_tauri_app(out, open_devtools = FALSE, verbose = FALSE)
  last <- rec$calls[[length(rec$calls)]]
  expect_equal(last$args, c("build", "--no-bundle", "--ci", "--target", "aarch64-apple-darwin", "--", "--locked"))
  expect_false("--features" %in% last$args)
  expect_false("SHINYTAURI_DEVTOOLS" %in% names(mockery::mock_args(run)[[1]]$env))
})

test_that("a run leaves the project's tauri.conf.json as export wrote it", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build()
  build_tauri_app(app, out, runtime_strategy = "system", verbose = FALSE)
  conf <- file.path(out, "src-tauri", "tauri.conf.json")
  before <- unname(tools::md5sum(conf))
  mockery::stub(run_tauri_app, "processx::run", mockery::mock(list(status = 0L)))
  run_tauri_app(out, verbose = FALSE)
  expect_equal(unname(tools::md5sum(conf)), before)
})

test_that("a verbose run says whether developer tools are opened at start", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build()
  build_tauri_app(app, out, runtime_strategy = "system", verbose = FALSE)
  mockery::stub(run_tauri_app, "processx::run", mockery::mock(list(status = 0L), cycle = TRUE))
  # The run's other lines are not under test.
  suppressMessages({
    expect_message(run_tauri_app(out, open_devtools = FALSE), "Developer tools: [^o]*not opened at start")
    expect_message(run_tauri_app(out, open_devtools = TRUE), "Developer tools: [^o]*opened at start")
  })
})

test_that("run_tauri_app uses the Rust version the app was built with", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build()
  build_tauri_app(app, out, runtime_strategy = "system", config = list(rust = list(version = "1.95.0")), verbose = FALSE)
  seen <- new.env()
  local_mocked_bindings(
    validate_rust_toolchain = function(targets = NULL, config = list()) assign("config", config, envir = seen),
    rust_toolchain = function(version = NULL) { assign("version", version, envir = seen); list(source = "path", bin_dir = "/fake/bin") }
  )
  mockery::stub(run_tauri_app, "processx::run", mockery::mock(list(status = 0L)))
  run_tauri_app(out, verbose = FALSE)
  expect_equal(seen$config, list(rust = list(version = "1.95.0")))
  expect_equal(seen$version, "1.95.0")
})

test_that("run_tauri_app checks the app indicator when the project selects the tray", {
  project <- function(features = NULL) {
    dir <- withr::local_tempdir(.local_envir = parent.frame())
    write_tauri_conf(dir, list(build = c(list(frontendDist = "../ui"),
                                         if (!is.null(features)) list(features = I(features)))))
    dir
  }
  expect_true(project_selects_tray(project("tray")))
  expect_true(project_selects_tray(project(c("devtools", "tray"))))
  expect_false(project_selects_tray(project("devtools")))
  expect_false(project_selects_tray(project()))

  app <- local_stub_app()
  local_fake_tauri_build()
  seen <- new.env()
  local_mocked_bindings(
    validate_platform_build_tools = function(..., tray = FALSE) assign("tray", tray, envir = seen)
  )
  mockery::stub(run_tauri_app, "processx::run", mockery::mock(list(status = 0L), cycle = TRUE))
  for (tray in c(TRUE, FALSE)) {
    out <- file.path(withr::local_tempdir(), "tauri-app")
    build_tauri_app(app, out, runtime_strategy = "system",
                    config = list(tray = list(enabled = tray)), verbose = FALSE)
    expect_identical(seen$tray, tray)
    seen$tray <- NULL
    run_tauri_app(out, verbose = FALSE)
    expect_identical(seen$tray, tray)
  }
})

test_that("run_tauri_app clears the resource copy too", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  rec <- local_fake_tauri_build()
  build_tauri_app(app, out, runtime_strategy = "system", verbose = FALSE)
  triple <- "aarch64-apple-darwin"
  copy <- file.path(cargo_target_dir("2.13.0", triple), triple, "release", "resources")
  dir.create(copy, recursive = TRUE, showWarnings = FALSE)
  writeLines("old", file.path(copy, "old"))
  mockery::stub(run_tauri_app, "processx::run", mockery::mock(list(status = 0L)))
  run_tauri_app(out, verbose = FALSE)
  expect_false(rec$resource_copy_found[[length(rec$resource_copy_found)]])
  expect_false(dir.exists(copy))
})

test_that("a copy run_tauri_app cannot delete warns, and the app still runs", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build()
  build_tauri_app(app, out, runtime_strategy = "system", verbose = FALSE)
  triple <- "aarch64-apple-darwin"
  copy <- file.path(cargo_target_dir("2.13.0", triple), triple, "release", "resources")
  stuck <- local_stuck_resource_copy()
  run <- mockery::mock(list(status = 0L))
  mockery::stub(run_tauri_app, "processx::run", run)

  res <- stuck$keep_left(run_tauri_app(out, verbose = FALSE))
  expect_equal(res, out)
  mockery::expect_called(run, 1)
  expect_length(stuck$left, 1)
  expect_same_path(stuck$left[[1]]$path, copy)
})

test_that("the build of a run gets no signing or update credentials", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_update_key(password = "hunter2")
  rec <- local_fake_tauri_build()
  local_fake_signer()
  build_tauri_app(app, out, runtime_strategy = "system", config = update_settings(), verbose = FALSE)
  mockery::stub(run_tauri_app, "processx::run", mockery::mock(list(status = 0L)))
  run_tauri_app(out, verbose = FALSE)
  call <- rec$calls[[length(rec$calls)]]
  expect_contains(call$args, "--no-bundle")
  expect_false(any(SIGNING_ENV_VARS %in% names(call$env)))
})

test_that("a folder that is not a Tauri project stops", {
  expect_error(run_tauri_app(withr::local_tempdir(), verbose = FALSE), class = "shinytauri_not_tauri_project")
})

test_that("the project check reads the same `~` as the build", {
  # fs reads `~` from R_FS_HOME (on Windows from USERPROFILE); R's `~`, which
  # tauri_app_command() builds from, stays HOME. A project that exists only
  # under fs's `~` is therefore not one the build would find.
  fs_home <- withr::local_tempdir()
  withr::local_envvar(R_FS_HOME = fs_home)
  name <- basename(tempfile("shinytauri-run-"))
  app <- local_stub_app()
  local_fake_tauri_build()
  build_tauri_app(app, file.path(fs_home, name), runtime_strategy = "system", verbose = FALSE)
  expect_true(fs::file_exists(fs::path("~", name, "src-tauri", "tauri.conf.json")))
  expect_false(dir.exists(path.expand(file.path("~", name))))
  mockery::stub(run_tauri_app, "processx::run", mockery::mock(list(status = 0L)))
  expect_error(run_tauri_app(file.path("~", name), verbose = FALSE),
               class = "shinytauri_not_tauri_project")
})

test_that("a non-zero exit stops with shinytauri_app_failed", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build()
  build_tauri_app(app, out, app_name = "Demo App", runtime_strategy = "system", verbose = FALSE)
  mockery::stub(run_tauri_app, "processx::run", mockery::mock(list(status = 3L)))
  expect_error(run_tauri_app(out, verbose = FALSE), class = "shinytauri_app_failed")
})

test_that("the Windows binary has .exe", {
  app <- local_stub_app(); out <- file.path(withr::local_tempdir(), "tauri-app")
  local_fake_tauri_build(platform = "win", arch = "x64")
  build_tauri_app(app, out, app_name = "Demo App", runtime_strategy = "system", verbose = FALSE)
  run <- mockery::mock(list(status = 0L))
  mockery::stub(run_tauri_app, "processx::run", run)
  run_tauri_app(out, verbose = FALSE)
  expect_match(mockery::mock_args(run)[[1]][[1]], "demo-app\\.exe$")
})
