local_linux_probes <- function(missing = character(0), env = parent.frame()) {
  testthat::local_mocked_bindings(
    linux_has_command = function(name) !name %in% missing,
    pkg_config_has = function(module, min_version = NULL) !module %in% missing,
    .env = env
  )
}

test_that("linux_distro_family reads ID and ID_LIKE", {
  expect_equal(linux_distro_family(withr::local_tempfile(lines = c("ID=ubuntu", "ID_LIKE=debian"))), "apt")
  expect_equal(linux_distro_family(withr::local_tempfile(lines = c('ID="rocky"', 'ID_LIKE="rhel centos fedora"'))), "dnf")
  expect_true(is.na(linux_distro_family(withr::local_tempfile(lines = "ID=arch"))))
  expect_true(is.na(linux_distro_family(file.path(tempdir(), "no-such-os-release"))))
})

test_that("check_linux_build_deps passes when everything is there", {
  local_linux_probes()
  res <- check_linux_build_deps(withr::local_tempfile(lines = "ID=debian"))
  expect_equal(res$missing, character(0))
  expect_null(res$hint)
})

test_that("check_linux_build_deps names the missing packages in one apt line", {
  local_linux_probes(missing = c("webkit2gtk-4.1", "librsvg-2.0"))
  res <- check_linux_build_deps(withr::local_tempfile(lines = c("ID=ubuntu", "ID_LIKE=debian")))
  expect_equal(res$missing, c("webkit", "rsvg"))
  expect_equal(res$hint, "sudo apt install libwebkit2gtk-4.1-dev librsvg2-dev")
})

test_that("check_linux_build_deps gives the dnf line on Fedora", {
  local_linux_probes(missing = c("cc", "dbus-1"))
  res <- check_linux_build_deps(withr::local_tempfile(lines = "ID=fedora"))
  expect_equal(res$hint, "sudo dnf install gcc dbus-devel")
})

test_that("without pkg-config every library counts as missing", {
  local_linux_probes(missing = "pkg-config")
  res <- check_linux_build_deps(withr::local_tempfile(lines = "ID=debian"))
  expect_equal(res$missing, c("pkg-config", "webkit", "dbus", "rsvg"))
  expect_equal(res$hint, "sudo apt install pkg-config libwebkit2gtk-4.1-dev libdbus-1-dev librsvg2-dev")
})

test_that("the app indicator library is optional and either one will do, but patchelf is required", {
  local_linux_probes(missing = c("ayatana-appindicator3-0.1", "appindicator3-0.1", "patchelf"))
  res <- check_linux_build_deps(withr::local_tempfile(lines = "ID=debian"))
  expect_equal(res$missing, "patchelf")
  expect_equal(res$hint, "sudo apt install patchelf")
  expect_equal(res$optional_missing, "appindicator")
  expect_equal(res$optional_hint, "sudo apt install libayatana-appindicator3-dev")

  local_linux_probes(missing = "ayatana-appindicator3-0.1")
  expect_equal(check_linux_build_deps(withr::local_tempfile(lines = "ID=debian"))$optional_missing,
               character(0))
})

test_that("the app indicator is required for a Linux build with a tray", {
  f <- withr::local_tempfile(lines = "ID=debian")
  local_linux_probes(missing = c("ayatana-appindicator3-0.1", "appindicator3-0.1"))
  cnd <- expect_error(validate_platform_build_tools("linux", f, "x64", tray = TRUE),
                      class = "shinytauri_linux_deps_missing")
  msg <- cli::ansi_strip(conditionMessage(cnd))
  expect_match(msg, "an app indicator library", fixed = TRUE)
  expect_match(msg, "libayatana-appindicator3-dev", fixed = TRUE)
  expect_no_error(validate_platform_build_tools("linux", f, "x64", tray = FALSE))
  expect_no_error(validate_platform_build_tools("linux", f, "x64"))

  res <- check_linux_build_deps(f, tray = TRUE)
  expect_equal(res$missing, "appindicator")
  expect_equal(res$optional_missing, character(0))

  # Either library will do.
  local_linux_probes(missing = "ayatana-appindicator3-0.1")
  expect_no_error(validate_platform_build_tools("linux", f, "x64", tray = TRUE))
})

test_that("an unknown distribution gets what to install instead of a command", {
  local_linux_probes(missing = c("webkit2gtk-4.1", "cc"))
  res <- check_linux_build_deps(withr::local_tempfile(lines = "ID=arch"))
  expect_null(res$hint)
  expect_equal(res$requirements, c("cc", "webkit2gtk-4.1 >= 2.40"))
})

test_that("pkg_config_has asks for the minimum version", {
  run <- mockery::mock(list(status = 0L, stdout = "", stderr = ""))
  mockery::stub(pkg_config_has, "run_command_safe", run)
  expect_true(pkg_config_has("webkit2gtk-4.1", "2.40"))
  expect_equal(mockery::mock_args(run)[[1]][[2]], c("--atleast-version=2.40", "webkit2gtk-4.1"))
})
