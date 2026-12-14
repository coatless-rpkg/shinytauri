# export() with the real Rust toolchain and Tauri CLI. The first build
# compiles Tauri into the cache's cargo target folder, about 1 GB, so these
# run only when asked.

# A copy of demo-single, in a folder of that name.
local_demo_single <- function(env = parent.frame()) {
  app <- fs::path(withr::local_tempdir(.local_envir = env), "demo-single")
  fs::dir_copy(system.file("demos", "demo-single", package = "shinytauri"), app)
  app
}

test_that("export builds demo-single under shinylive with the real toolchain", {
  skip_on_cran()
  skip_if_not(identical(Sys.getenv("SHINYTAURI_TEST_E2E"), "true"),
              "set SHINYTAURI_TEST_E2E=true to build for real")
  skip_if_no_cargo()
  skip_if_not_installed("shinylive")

  res <- export(local_demo_single(), fs::path(withr::local_tempdir(), "out"),
                runtime_strategy = "shinylive", verbose = FALSE)
  expect_no_error(validate_build_output(res$tauri_app, build_bundles(detect_current_platform())))
})

test_that("export builds demo-single under system with the real toolchain", {
  skip_on_cran()
  skip_if_not(identical(Sys.getenv("SHINYTAURI_TEST_E2E"), "true"),
              "set SHINYTAURI_TEST_E2E=true to build for real")
  skip_if_no_cargo()

  res <- export(local_demo_single(), fs::path(withr::local_tempdir(), "out"),
                runtime_strategy = "system", verbose = FALSE)
  expect_no_error(validate_build_output(res$tauri_app, build_bundles(detect_current_platform())))
  expect_true(fs::file_exists(fs::path(res$tauri_app, "resources", "app", "app.R")))
  settings <- jsonlite::read_json(fs::path(res$tauri_app, "resources", "shinytauri.json"))
  expect_equal(settings$backend, "native-r")
})

test_that("e2e: a container export builds and bundles the Dockerfile", {
  skip_on_cran()
  skip_if_not(identical(Sys.getenv("SHINYTAURI_TEST_E2E"), "true"),
              "set SHINYTAURI_TEST_E2E=true to build for real")
  skip_if_no_cargo()
  # The build needs no engine, and no R test runs a real one.
  local_mocked_bindings(validate_container_available = function(...) "docker")

  res <- export(local_demo_single(), fs::path(withr::local_tempdir(), "out"),
                runtime_strategy = "container", verbose = FALSE)
  expect_no_error(validate_build_output(res$tauri_app, build_bundles(detect_current_platform())))
  settings <- jsonlite::read_json(fs::path(res$tauri_app, "resources", "shinytauri.json"))
  expect_equal(settings$backend, "container")

  # Only a macOS bundle can be read without installing or unpacking it.
  skip_if_not(identical(detect_current_platform(), "mac"),
              "only a macOS bundle's resources are checked")
  conf <- jsonlite::read_json(fs::path(res$tauri_app, "src-tauri", "tauri.conf.json"))
  resources <- fs::path(res$tauri_app, "dist", paste0(conf$productName, ".app"),
                        "Contents", "Resources", "resources")
  expect_true(fs::file_exists(fs::path(resources, "dockerfiles", "Dockerfile")))
})
