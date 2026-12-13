# Moved from shinyelectron afb9f1e tests/testthat/test-build-package-json.R:103-107, 112-175, 389-400.

test_that("icon_asset_path lowercases the extension", {
  # electron-builder up to 26.14 reads the icon format from a lower-case
  # extension only.
  expect_equal(icon_asset_path("branding/logo.png"), "assets/icon.png")
  expect_equal(icon_asset_path("C:/Art/LOGO.ICNS"), "assets/icon.icns")
})

test_that("icon_size reads the size of the image from the file header", {
  expect_equal(icon_size(local_png_icon(1024)), 1024)
  expect_equal(icon_size(local_png_icon(512, fileext = ".PNG")), 512)
  # The shorter side of a PNG
  expect_equal(icon_size(local_png_icon(1024, 300)), 300)
  # The largest image of an .ico file
  expect_equal(icon_size(local_ico_icon(c(16, 256, 48))), 256)
  expect_equal(icon_size(local_ico_icon(c(16, 48))), 48)
  # The largest PNG image of 256x256 or more in an .icns file, 0 without one
  expect_equal(icon_size(local_icns_icon(c("ic07", "ic13", "ic10"))), 1024)
  expect_equal(icon_size(local_icns_icon(c("info", "ic08"))), 256)
  expect_equal(icon_size(local_icns_icon(c("is32", "il32", "ic07"))), 0)
  expect_equal(icon_size(local_icns_icon("ic10", png = FALSE)), 0)
})

test_that("icon_size is NA when it cannot read the file as its format", {
  expect_identical(icon_size(fs::path(withr::local_tempdir(), "icon.png")),
                   NA_real_)
  expect_identical(icon_size("logo.svg"), NA_real_)
  for (ext in c(".png", ".ico", ".icns")) {
    fake <- withr::local_tempfile(fileext = ext)
    writeBin(as.raw(1:16), fake)
    expect_identical(icon_size(fake), NA_real_)
  }
  # An .icns entry whose length is shorter than its own header
  broken <- withr::local_tempfile(fileext = ".icns")
  writeBin(c(charToRaw("icns"), icon_uint32(16), charToRaw("ic10"),
             icon_uint32(0)), broken)
  expect_identical(icon_size(broken), NA_real_)
})

test_that("installer_license_path keeps the license format", {
  expect_equal(installer_license_path("docs/EULA.RTF"), "build/installer-license.rtf")
  expect_equal(installer_license_path("terms.html"), "build/installer-license.html")
  expect_equal(installer_license_path("LICENSE"), "build/installer-license.txt")
})

test_that("installer_license_path renames .htm licenses to .html", {
  # electron-builder renders a license as HTML only when it ends in .html.
  expect_equal(installer_license_path("terms.htm"), "build/installer-license.html")
  expect_equal(installer_license_path("TERMS.HTM"), "build/installer-license.html")
})
