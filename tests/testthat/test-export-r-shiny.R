test_that("export validates R app structure for r-shiny type", {
  local_no_tauri_lookup()
  tmpdir <- tempfile()
  dir.create(tmpdir)
  on.exit(unlink(tmpdir, recursive = TRUE), add = TRUE)

  # No app.R or server.R -- should fail at app structure validation
  expect_error(
    export(appdir = tmpdir, destdir = tempfile(), app_type = "r-shiny",
           build = FALSE, verbose = FALSE),
    "app.R|server.R"
  )
})

test_that("export copies app source for r-shiny without conversion", {
  local_no_tauri_lookup()
  skip_if_not_installed("renv")
  local_no_repo_check()
  local_no_sysreqs_lookup()
  tmpdir <- tempfile()
  dir.create(tmpdir)
  writeLines("library(shiny)\nshinyApp(ui = fluidPage(), server = function(input, output) {})",
             file.path(tmpdir, "app.R"))
  outdir <- tempfile()
  on.exit(unlink(c(tmpdir, outdir), recursive = TRUE), add = TRUE)

  # Mock build_tauri_app to avoid needing Node.js
  mockery::stub(export, "build_tauri_app", function(...) tempdir())

  result <- export(appdir = tmpdir, destdir = outdir, app_type = "r-shiny",
                   runtime_strategy = "system", build = TRUE, verbose = FALSE)

  # Verify the app was copied (not shinylive-converted)
  expect_true(fs::dir_exists(fs::path(outdir, "shiny-app")))
  expect_true(fs::file_exists(fs::path(outdir, "shiny-app", "app.R")))
  # No shinylive-app directory should exist
  expect_false(fs::dir_exists(fs::path(outdir, "shinylive-app")))
})

test_that("export defaults runtime_strategy to shinylive when NULL", {
  local_no_tauri_lookup()
  tmpdir <- tempfile()
  dir.create(tmpdir)
  writeLines("library(shiny)\nshinyApp(ui = fluidPage(), server = function(input, output) {})",
             file.path(tmpdir, "app.R"))
  outdir <- tempfile()
  on.exit(unlink(c(tmpdir, outdir), recursive = TRUE), add = TRUE)

  build_rec <- mockery::mock(tempdir())
  mockery::stub(export, "build_tauri_app", build_rec)
  # Stub the shinylive conversion too: it depends on pkgcache, which
  # complains under R CMD check (R_USER_CACHE_DIR is unset there) and is
  # not the behaviour under test here.
  mockery::stub(export, "convert_app_to_shinylive", function(...) tempdir())

  export(appdir = tmpdir, destdir = outdir, app_type = "r-shiny",
         runtime_strategy = NULL, build = TRUE, verbose = FALSE)

  expect_equal(mockery::mock_args(build_rec)[[1]]$runtime_strategy, "shinylive")
})

test_that("export passes system strategy to build_tauri_app", {
  local_no_tauri_lookup()
  skip_if_not_installed("renv")
  local_no_repo_check()
  local_no_sysreqs_lookup()
  tmpdir <- tempfile()
  dir.create(tmpdir)
  writeLines("library(shiny)\nshinyApp(ui = fluidPage(), server = function(input, output) {})",
             file.path(tmpdir, "app.R"))
  outdir <- tempfile()
  on.exit(unlink(c(tmpdir, outdir), recursive = TRUE), add = TRUE)

  build_rec <- mockery::mock(tempdir())
  mockery::stub(export, "build_tauri_app", build_rec)

  export(appdir = tmpdir, destdir = outdir, app_type = "r-shiny",
         runtime_strategy = "system", build = TRUE, verbose = FALSE)

  expect_equal(mockery::mock_args(build_rec)[[1]]$runtime_strategy, "system")
})
