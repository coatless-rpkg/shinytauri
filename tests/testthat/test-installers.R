# The installers a build makes, and the settings they follow.

test_that("one_click: true and a fixed install folder warn that they do nothing", {
  check <- function(...) validate_config(list(installer = list(...)))
  expect_null(default_config()$installer$one_click)
  expect_warning(check(one_click = TRUE), class = "shinytauri_installer_key_ignored")
  expect_warning(check(allow_to_change_installation_directory = FALSE),
                 class = "shinytauri_installer_key_ignored")
  expect_no_warning(check(one_click = FALSE, allow_to_change_installation_directory = TRUE))
  # The directory page does not depend on one_click.
  expect_no_error(check(allow_to_change_installation_directory = TRUE))
})

# --- sitrep ---

test_that("windows_installer_tools finds makensis, the downloads and VBScript", {
  root <- withr::local_tempdir()
  withr::local_envvar(LOCALAPPDATA = file.path(root, "local"), SystemRoot = file.path(root, "win"),
                      NSIS_PATH = NA, PATH = file.path(root, "empty"))
  expect_equal(windows_installer_tools(),
               list(makensis = NULL, nsis = FALSE, wix = FALSE, vbscript = FALSE))

  for (dir in c("local/tauri/NSIS-3.13", "local/tauri/WixTools-3.14.1", "win/System32", "nsis")) {
    dir.create(file.path(root, dir), recursive = TRUE)
  }
  file.create(file.path(root, "win", "System32", "vbscript.dll"))
  file.create(file.path(root, "nsis", "makensis.exe"))
  withr::local_envvar(NSIS_PATH = file.path(root, "nsis"))
  found <- windows_installer_tools()
  expect_same_path(found$makensis, file.path(root, "nsis", "makensis.exe"))
  expect_equal(found[c("nsis", "wix", "vbscript")], list(nsis = TRUE, wix = TRUE, vbscript = TRUE))
})

test_that("sitrep_tauri_build_tools describes the installer tools on Windows", {
  local_host("win", "x64")
  local_mocked_bindings(
    find_msvc = function(...) "C:\\BuildTools",
    webview2_version = function() "131.0.2903.112",
    windows_installer_tools = function() {
      list(makensis = NULL, nsis = FALSE, wix = FALSE, vbscript = FALSE)
    }
  )
  msgs <- testthat::capture_messages(res <- sitrep_tauri_build_tools())
  # Only an msi needs WiX and VBScript, so nothing here is an issue.
  expect_length(res$issues, 0)
  expect_length(res$recommendations, 0)
  expect_false(res$tools$installers$vbscript)
  for (what in c("NSIS", "WiX", "VBScript")) {
    expect_true(any(grepl(what, msgs, fixed = TRUE)), info = what)
  }

  local_mocked_bindings(windows_installer_tools = function() {
    list(makensis = "C:/nsis/makensis.exe", nsis = TRUE, wix = TRUE, vbscript = TRUE)
  })
  msgs <- testthat::capture_messages(sitrep_tauri_build_tools())
  expect_true(any(grepl("makensis.exe", msgs, fixed = TRUE)))
})
