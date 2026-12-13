test_that("xcode_clt_path reads xcode-select", {
  mockery::stub(xcode_clt_path, "run_command_safe", function(...) {
    list(status = 0L, stdout = "/Library/Developer/CommandLineTools\n", stderr = "")
  })
  expect_equal(xcode_clt_path(), "/Library/Developer/CommandLineTools")
  mockery::stub(xcode_clt_path, "run_command_safe", function(...) {
    list(status = 2L, stdout = "", stderr = "xcode-select: error: unable to get active developer directory")
  })
  expect_null(xcode_clt_path())
})

test_that("find_msvc asks vswhere for the C++ x64 tools", {
  vswhere <- withr::local_tempfile(lines = "")
  run <- mockery::mock(list(status = 0L, stdout = "C:\\BuildTools\r\n", stderr = ""))
  mockery::stub(find_msvc, "run_command_safe", run)
  expect_equal(find_msvc(vswhere), "C:\\BuildTools")
  expect_equal(mockery::mock_args(run)[[1]][[2]],
               c("-latest", "-products", "*", "-requires",
                 "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
                 "-property", "installationPath"))
})

test_that("find_msvc is NULL without vswhere, or when vswhere finds nothing", {
  expect_null(find_msvc(file.path(tempdir(), "no-vswhere.exe")))
  vswhere <- withr::local_tempfile(lines = "")
  mockery::stub(find_msvc, "run_command_safe", function(...) list(status = 0L, stdout = "", stderr = ""))
  expect_null(find_msvc(vswhere))
})

test_that("webview2_version reads pv and treats 0.0.0.0 as missing", {
  run <- mockery::mock(
    list(status = 1L, stdout = "", stderr = "ERROR: The system was unable to find the specified registry key or value."),
    list(status = 0L, stdout = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}\r\n    pv    REG_SZ    131.0.2903.112\r\n", stderr = "")
  )
  mockery::stub(webview2_version, "run_command_safe", run)
  expect_equal(webview2_version(), "131.0.2903.112")
  mockery::stub(webview2_version, "run_command_safe", function(...) {
    list(status = 0L, stdout = "    pv    REG_SZ    0.0.0.0\r\n", stderr = "")
  })
  expect_null(webview2_version())
})
