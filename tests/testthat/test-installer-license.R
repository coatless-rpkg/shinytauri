# Writes `bytes` to a license file called `name`, copies it into a fresh
# project with copy_installer_license(), and returns the path and the bytes of
# the copy.
copied_license <- function(bytes, name = "LICENSE.txt", bundles = "nsis") {
  root <- withr::local_tempdir()
  src <- file.path(root, name)
  writeBin(bytes, src)
  dest <- copy_installer_license(
    file.path(root, "project"),
    list(installer = list(license_file = src)), bundles
  )
  expect_identical(readBin(src, "raw", n = file.size(src)), bytes)
  list(path = basename(dest), copy = readBin(dest, "raw", n = file.size(dest)))
}

bom <- as.raw(c(0xef, 0xbb, 0xbf))
utf8 <- charToRaw(enc2utf8("Copyright © 2026 “Demo”"))

test_that("the copy of a text license is UTF-8 without a byte order mark", {
  # Tauri puts the mark in front of every license itself.
  expect_equal(copied_license(utf8), list(path = "license.txt", copy = utf8))
  expect_equal(copied_license(c(bom, utf8))$copy, utf8)
  # A license without an extension is plain text too.
  expect_equal(copied_license(utf8, "LICENSE"), list(path = "license.txt", copy = utf8))

  ascii <- charToRaw("Copyright (c) 2026 Demo\r\nTerms\r\n")
  expect_equal(copied_license(ascii)$copy, ascii)
})

test_that("a license in another encoding becomes UTF-8", {
  text <- "Terms © café"
  latin1 <- iconv(text, "UTF-8", "latin1", toRaw = TRUE)[[1]]
  expect_equal(copied_license(latin1)$copy, charToRaw(enc2utf8(text)))
  for (encoding in c("UTF-16LE", "UTF-16BE")) {
    mark <- as.raw(if (encoding == "UTF-16LE") c(0xff, 0xfe) else c(0xfe, 0xff))
    utf16 <- c(mark, iconv(text, "UTF-8", encoding, toRaw = TRUE)[[1]])
    expect_equal(copied_license(utf16)$copy, charToRaw(enc2utf8(text)))
  }
})

test_that("an RTF license is copied as it is, under the one name Tauri's msi step knows", {
  rtf <- c(charToRaw("{\\rtf1 "), as.raw(0xe9), charToRaw("}\r\n"))
  for (bundles in list("nsis", c("nsis", "msi"))) {
    expect_equal(copied_license(rtf, "EULA.RTF", bundles), list(path = ".rtf", copy = rtf))
  }
})

test_that("an msi gets an RTF copy of a text license", {
  res <- copied_license(charToRaw("Use {it}\n"), bundles = c("nsis", "msi"))
  expect_equal(res$path, ".rtf")
  rtf <- rawToChar(res$copy)
  expect_match(rtf, "^\\{\\\\rtf1")
  expect_match(rtf, "Use \\{it\\}", fixed = TRUE)
})

test_that("license_rtf escapes what RTF and code page 1252 would change", {
  body <- function(text) sub("\\\\par\\}$", "", sub("^.*\\\\fs22 ", "", license_rtf(text)))
  expect_equal(body("a\\b {c}"), "a\\\\b \\{c\\}")
  expect_equal(body("one\r\ntwo\rthree\n\nfour\n\n"),
               "one\\par two\\par three\\par \\par four")
  expect_equal(body("a\tb\fc"), "a\\tab bc")
  expect_equal(body("© “x”"), "\\u169? \\u8220?x\\u8221?")
  # Above 32767 the number is negative, and above U+FFFF there are two.
  expect_equal(body("！"), "\\u-255?")
  expect_equal(body("\U0001f600"), "\\u-10179?\\u-8704?")
  expect_false(any(charToRaw(license_rtf("売 café")) > as.raw(0x7e)))
  expect_match(license_rtf(""), "\\\\par\\}$")
})

test_that("a license is copied only for an installer that shows it", {
  license <- withr::local_tempfile(fileext = ".txt")
  writeLines("Terms of use", license)
  project <- withr::local_tempdir()
  config <- list(installer = list(license_file = license))
  for (bundles in list(c("app", "dmg"), c("appimage", "deb", "rpm"))) {
    expect_null(copy_installer_license(project, config, bundles))
  }
  expect_null(copy_installer_license(project, list(), "nsis"))
  expect_length(list.files(project, all.files = TRUE, no.. = TRUE), 0)
})

test_that("copy_installer_license explains where a missing license is looked up", {
  project <- withr::local_tempdir()
  cfg <- list(installer = list(license_file = "missing-license.txt"))
  err <- expect_error(copy_installer_license(project, cfg, "nsis"),
                      class = "shinytauri_license_not_found")
  expect_match(conditionMessage(err), "relative\\s+to\\s+the\\s+app\\s+directory")
  expect_match(conditionMessage(err), "relative\\s+to\\s+the\\s+working\\s+directory")
})
