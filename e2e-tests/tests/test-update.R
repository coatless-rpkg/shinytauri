testthat::local_edition(3)
source("../smoke-lib.R")
source("../installed-lib.R")
source("../update-lib.R")

# A project whose dist/ has an update for two Windows installers.
local_project <- function(env = parent.frame()) {
  project <- withr::local_tempdir(.local_envir = env)
  dist <- file.path(project, "dist")
  dir.create(dist)
  entry <- function(file) list(signature = paste("of", file),
                               url = paste0("http://127.0.0.1:1234/", file))
  writeLines("setup", file.path(dist, "app-setup.exe"))
  writeLines("msi", file.path(dist, "app.msi"))
  jsonlite::write_json(list(version = "1.1.0", platforms = list(
    "windows-x86_64-nsis" = entry("app-setup.exe"),
    "windows-x86_64-msi" = entry("app.msi"),
    "windows-x86_64" = entry("app-setup.exe")
  )), file.path(dist, "latest.json"), auto_unbox = TRUE)
  project
}

test_that("update_args knows each system's installers", {
  expect_equal(update_args(character(), "mac")$installers, "app")
  expect_equal(update_args(character(), "linux")$installers, "appimage")
  expect_equal(update_args(character(), "win")$installers, "nsis")
  expect_equal(update_args(c("--installers", "nsis,msi"), "win")$installers,
               c("nsis", "msi"))
  expect_error(update_args(c("--installers", "msi"), "linux"), "appimage")
  expect_error(update_args(c("--installers", ""), "win"), "nsis, msi")
  expect_true(update_args("--sign", "linux")$sign)
  expect_error(update_args("--sign", "mac"), "not for macOS")
})

test_that("file_sums tells a changed byte, in a file and in a folder", {
  dir <- withr::local_tempdir()
  file <- file.path(dir, ".hidden")
  writeBin(as.raw(1:9), file)
  before <- list(file_sums(dir), file_sums(file))
  expect_named(before[[1]], ".hidden")
  change_byte(file)
  expect_equal(readBin(file, "raw", 20), as.raw(c(1:4, 4, 6:9)))
  expect_false(identical(file_sums(dir), before[[1]]))
  expect_false(identical(file_sums(file), before[[2]]))
})

test_that("serve_update puts the build's own files into the feed", {
  project <- local_project()
  feed <- withr::local_tempdir()
  writeLines("old", file.path(feed, "old.msi"))
  expect_equal(serve_update(project, feed, "msi"), "app.msi")
  expect_setequal(list.files(feed), c("latest.json", "app.msi"))
  served <- file.path(feed, c("latest.json", "app.msi"))
  built <- file.path(project, "dist", c("latest.json", "app.msi"))
  expect_equal(unname(tools::md5sum(served)), unname(tools::md5sum(built)))
  expect_error(serve_update(project, feed, "appimage"), "no appimage")
})

test_that("edit_feed changes the version or one file's signature", {
  feed <- withr::local_tempdir()
  serve_update(local_project(), feed, "nsis")
  read <- function() jsonlite::read_json(file.path(feed, "latest.json"))
  edit_feed(feed, version = "0.9.0")
  expect_equal(read()$version, "0.9.0")
  edit_feed(feed, file = "app-setup.exe", signature = "other")
  expect_equal(vapply(read()$platforms, `[[`, "", "signature"),
               c("windows-x86_64-nsis" = "other", "windows-x86_64-msi" = "of app.msi",
                 "windows-x86_64" = "other"))
})

test_that("press_in_titled reads the title again before each search", {
  seen <- new.env()
  seen$titles <- character()
  title <- function() if (length(seen$titles) == 0L) "Old" else "New"
  press <- function(title, key, wait) {
    seen$titles <- c(seen$titles, title)
    list(lines = paste(key, title), error = if (title == "Old") "no window")
  }
  expect_equal(press_in_titled(title, "ctrl+q", 60, press),
               list(lines = "ctrl+q New", error = NULL))
  expect_equal(seen$titles, c("Old", "New"))
  sent <- press_in_titled(function() "Old", "ctrl+q", 0, press)
  expect_equal(sent$error, "no window")
  sent <- press_in_titled(function() character(), "ctrl+q", 0, press)
  expect_match(sent$error, "no title")
})
