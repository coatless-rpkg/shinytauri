test_that("export() converts the app, builds it and returns the project", {
  app <- local_stub_app(); dest <- file.path(withr::local_tempdir(), "out")
  local_fake_tauri_build()
  local_mocked_bindings(convert_app_to_shinylive = function(appdir, destdir, ...) {
    out <- fs::path(destdir, "shinylive-app")
    fs::dir_create(out)
    writeLines("<html></html>", fs::path(out, "index.html"))
    out
  })
  res <- export(app, dest, app_name = "Demo App", verbose = FALSE)
  expect_same_path(res$tauri_app, file.path(dest, "tauri-app"))
  expect_true(file.exists(file.path(res$tauri_app, "resources", "app", "index.html")))
  expect_setequal(list.files(file.path(res$tauri_app, "dist")),
                  c("Demo App.app", "Demo App_1.0.0_aarch64.dmg"))
})

test_that("export() for another system stops before converting anything", {
  app <- local_stub_app(); dest <- file.path(withr::local_tempdir(), "out")
  local_fake_tauri_build(platform = "mac")
  converted <- withr::local_tempdir()
  convert_rec <- mockery::mock(converted)
  prepare_rec <- mockery::mock(list(converted_app = converted))
  local_mocked_bindings(convert_app_to_shinylive = convert_rec,
                        prepare_native_app_files = prepare_rec)
  expect_error(export(app, dest, platform = "win", arch = "x64", verbose = FALSE),
               class = "shinytauri_cross_build")
  mockery::expect_called(convert_rec, 0)
  mockery::expect_called(prepare_rec, 0)
  expect_length(list.files(dest, recursive = TRUE, all.files = TRUE), 0)
})
