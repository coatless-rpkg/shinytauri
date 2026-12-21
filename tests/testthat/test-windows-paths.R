# The Windows installer builders open each resource as
# <project>/src-tauri/../resources/<file>. tauri-cli runs in src-tauri as
# processx normalizes it. tauri.conf.json names the resources ../resources/.
project_path <- function(project) normalizePath(project, winslash = "/")
bundler_prefix <- function(project) {
  file.path(project_path(project), "src-tauri", "..", "resources", "")
}

# Puts a file under the project's resources whose bundler path is `length`
# characters long, in folders of at most 100 characters. Returns the path as
# the bundler opens it. The file's own path is 13 characters shorter, without
# "src-tauri/../". Windows creates no file of 260 characters or more unless long
# paths are switched on, so keep `length` at 261 or less.
local_resource_of_length <- function(project, length, folder = NULL) {
  left <- length - nchar(bundler_prefix(project))
  parts <- folder
  left <- left - sum(nchar(folder) + 1L)
  while (left > 101L) {
    parts <- c(parts, strrep("d", 100L))
    left <- left - 101L
  }
  rel <- do.call(file.path, as.list(c(parts, strrep("f", left))))
  path <- file.path(project, "resources", rel)
  dir.create(dirname(path), recursive = TRUE, showWarnings = FALSE)
  writeLines("x", path)
  paste0(bundler_prefix(project), rel)
}

prepare_win_project <- function(out) {
  setup_tauri_project(out, verbose = FALSE)
  copy_app_files(local_stub_app(env = parent.frame()), out, "r-shiny",
                 runtime_strategy = "system", verbose = FALSE)
  process_templates(out, "Demo App", "r-shiny", runtime_strategy = "system",
                    platform = "win", verbose = FALSE)
}

build_win <- function(out) {
  build_for_platforms(out, "win", "x64", verbose = FALSE,
                      identity = tauri_identity(NULL, "Demo App"),
                      cli = "/fake/cargo-tauri")
}

test_that("a resource path of 259 characters fits the Windows installers", {
  project <- withr::local_tempdir()
  path <- local_resource_of_length(project, 259L)
  expect_equal(nchar(path), 259L)
  expect_invisible(check_windows_path_lengths(project))
})

test_that("a resource path of 260 characters stops with the room the project has", {
  project <- withr::local_tempdir()
  path <- local_resource_of_length(project, 260L)
  err <- expect_error(check_windows_path_lengths(project),
                      class = "shinytauri_windows_path_too_long")
  expect_equal(err$paths, path)
  # One character fewer in the project's own path and the file fits.
  expect_equal(err$room, nchar(project_path(project)) - 1L)
  msg <- rlang::cnd_message(err)
  expect_match(msg, "260 characters", fixed = TRUE)
  expect_match(msg, as.character(err$room), fixed = TRUE)
})

test_that("every path that is too long is counted, the longest first", {
  project <- withr::local_tempdir()
  shorter <- local_resource_of_length(project, 260L, folder = "a")
  longest <- local_resource_of_length(project, 261L, folder = ".hidden")
  local_resource_of_length(project, 200L, folder = "b")
  err <- expect_error(check_windows_path_lengths(project),
                      class = "shinytauri_windows_path_too_long")
  expect_equal(err$paths, c(longest, shorter))
  expect_match(rlang::cnd_message(err), "2 files", fixed = TRUE)
})

test_that("a file that is too long in any folder gets no folder advice", {
  project <- withr::local_tempdir()
  local_resource_of_length(project, 259L)
  # A lower limit leaves 3 characters for the folder. The shortest has 4.
  limit <- 259L - nchar(project_path(project)) + 3L
  err <- expect_error(check_windows_path_lengths(project, limit = limit),
                      class = "shinytauri_windows_path_too_long")
  expect_equal(err$room, 3L)
  expect_match(rlang::cnd_message(err), "Shorten", fixed = TRUE)
})

test_that("a Windows build stops before Tauri runs when a resource path is too long", {
  rec <- local_fake_tauri_build("win", "x64")
  out <- file.path(withr::local_tempdir(), "tauri-app")
  prepare_win_project(out)
  local_resource_of_length(out, 260L)

  err <- expect_error(build_win(out), class = "shinytauri_build_failed")
  expect_s3_class(err$parent, "shinytauri_windows_path_too_long")
  ran <- vapply(rec$calls, function(call) call$args[[1]], "")
  expect_false("build" %in% ran)
})

test_that("a Windows build with short paths goes on to Tauri", {
  rec <- local_fake_tauri_build("win", "x64")
  out <- file.path(withr::local_tempdir(), "tauri-app")
  prepare_win_project(out)
  local_resource_of_length(out, 259L)

  build_win(out)
  ran <- vapply(rec$calls, function(call) call$args[[1]], "")
  expect_true("build" %in% ran)
})

test_that("a build without a Windows installer skips the check", {
  local_fake_tauri_build()
  out <- file.path(withr::local_tempdir(), "tauri-app")
  setup_tauri_project(out, verbose = FALSE)
  copy_app_files(local_stub_app(), out, "r-shiny", runtime_strategy = "system",
                 verbose = FALSE)
  process_templates(out, "Demo App", "r-shiny", runtime_strategy = "system",
                    platform = "mac", verbose = FALSE)
  local_resource_of_length(out, 260L)

  expect_no_error(build_for_platforms(out, "mac", "arm64", verbose = FALSE,
                                      identity = tauri_identity(NULL, "Demo App"),
                                      cli = "/fake/cargo-tauri"))
})
