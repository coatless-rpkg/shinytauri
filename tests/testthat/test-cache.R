# Tests for the cache-management functions. cache_dir() points at a
# temporary directory, through mockery::stub() or local_cache_root(), so
# nothing touches the user's real cache.

test_that("cache_dir(create = FALSE) returns a path without creating it", {
  p <- cache_dir(create = FALSE)
  expect_type(p, "character")
  expect_true(nzchar(p))
})

test_that("cache_info returns an empty data frame when nothing is cached", {
  empty <- file.path(tempfile("cache-"), "missing")
  mockery::stub(cache_info, "cache_dir", function(...) empty)
  withr::local_envvar(LOCALAPPDATA = empty)
  df <- cache_info(quiet = TRUE)
  expect_s3_class(df, "data.frame")
  expect_identical(nrow(df), 0L)
})

test_that("cache_info lists Rust toolchains, Tauri CLIs and Cargo build caches", {
  root <- local_cache_root()
  toolchains <- file.path(root, "rust", "rustup", "toolchains")
  dir.create(file.path(toolchains, "1.100.1-aarch64-apple-darwin"), recursive = TRUE)
  dir.create(file.path(toolchains, "stable-x86_64-unknown-linux-musl"), recursive = TRUE)
  dir.create(file.path(root, "rust", "rustup", "downloads"), recursive = TRUE)
  dir.create(file.path(root, "tauri-cli", "mac", "arm64", "2.13.0"), recursive = TRUE)
  dir.create(file.path(root, "tauri-cli", "mac", "arm64", "2.14.0.staging-123"), recursive = TRUE)
  dir.create(file.path(root, "cargo-target", "2.13.0", "x86_64-pc-windows-msvc"), recursive = TRUE)
  dir.create(file.path(root, "cargo-target", "2.13.0", "release"), recursive = TRUE)

  df <- cache_info(quiet = TRUE)
  df <- df[order(df$runtime), c("runtime", "version", "platform", "arch")]
  expect_equal(df, data.frame(
    runtime = c("cargo-target", "rust", "tauri-cli"),
    version = c("2.13.0", "1.100.1", "2.13.0"),
    platform = c("win", "mac", "mac"),
    arch = c("x64", "arm64", "arm64")
  ), ignore_attr = TRUE)
})

test_that("cache_info lists the short Windows targets", {
  root <- local_cache_root()
  local_host("win", "x64")
  local <- withr::local_tempdir()
  withr::local_envvar(LOCALAPPDATA = local)
  target <- file.path(local, "shinytauri", "ct", "2.13.0", "target")
  for (triple in c("x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc")) {
    dir.create(file.path(target, triple), recursive = TRUE)
  }
  # The host's build-script output is not a target, but it counts in the total.
  dir.create(file.path(target, "release"))
  writeBin(raw(2048), file.path(target, "release", "build-script"))
  # An older build cache, kept inside the cache, is still listed.
  old <- file.path(root, "cargo-target", "2.12.0", "x86_64-pc-windows-msvc")
  dir.create(old, recursive = TRUE)

  df <- cache_info(quiet = TRUE)
  df <- df[order(df$version, df$arch), ]
  expect_equal(df[c("runtime", "version", "platform", "arch")], data.frame(
    runtime = "cargo-target",
    version = c("2.12.0", "2.13.0", "2.13.0"),
    platform = "win",
    arch = c("x64", "arm64", "x64")
  ), ignore_attr = TRUE)
  expect_same_path(df$path, c(old, file.path(target, c("aarch64-pc-windows-msvc", "x86_64-pc-windows-msvc"))))

  messages <- capture_messages(utils::capture.output(cache_info()))
  expect_true(any(grepl("Total cache size: 2K", messages, fixed = TRUE)))
})

test_that("cache_remove deletes only the targeted version", {
  root <- tempfile("cache-")
  on.exit(unlink(root, recursive = TRUE), add = TRUE)
  keep <- file.path(root, "r", "mac", "arm64", "4.4.1")
  drop <- file.path(root, "r", "mac", "arm64", "4.5.3")
  dir.create(keep, recursive = TRUE)
  dir.create(drop, recursive = TRUE)
  mockery::stub(cache_remove, "cache_dir", function(...) root)

  expect_true(cache_remove("r", "4.5.3", "mac", "arm64"))
  expect_false(dir.exists(drop))
  expect_true(dir.exists(keep))
})

test_that("cache_remove requires platform and arch for r/python", {
  root <- tempfile("cache-")
  on.exit(unlink(root, recursive = TRUE), add = TRUE)
  dir.create(root)
  mockery::stub(cache_remove, "cache_dir", function(...) root)
  expect_error(cache_remove("r", "4.5.3"), "platform",
               class = "shinytauri_cache_target_required")
})

test_that("cache_remove deletes one Rust toolchain and its update hash", {
  root <- local_cache_root()
  rustup <- file.path(root, "rust", "rustup")
  drop <- file.path(rustup, "toolchains", "1.100.1-aarch64-apple-darwin")
  keep <- file.path(rustup, "toolchains", "1.99.0-aarch64-apple-darwin")
  hash <- file.path(rustup, "update-hashes", "1.100.1-aarch64-apple-darwin")
  dir.create(drop, recursive = TRUE)
  dir.create(keep, recursive = TRUE)
  dir.create(dirname(hash), recursive = TRUE)
  writeLines("abc", hash)

  expect_true(cache_remove("rust", "1.100.1", "mac", "arm64"))
  expect_false(dir.exists(drop))
  expect_false(file.exists(hash))
  expect_true(dir.exists(keep))
})

test_that("cache_remove deletes one target of a Cargo build cache", {
  root <- local_cache_root()
  local_host("mac", "arm64")
  drop <- file.path(root, "cargo-target", "2.13.0", "x86_64-apple-darwin")
  keep <- file.path(root, "cargo-target", "2.13.0", "aarch64-apple-darwin")
  dir.create(file.path(drop, "target"), recursive = TRUE)
  dir.create(file.path(keep, "target"), recursive = TRUE)

  expect_true(cache_remove("cargo-target", "2.13.0", "mac", "x64"))
  expect_false(dir.exists(drop))
  expect_true(dir.exists(keep))
})

test_that("cache_remove deletes one Windows triple and keeps the host output", {
  root <- local_cache_root()
  local_host("win", "x64")
  local <- withr::local_tempdir()
  withr::local_envvar(LOCALAPPDATA = local)
  target <- file.path(local, "shinytauri", "ct", "2.13.0", "target")
  drop <- file.path(target, "x86_64-pc-windows-msvc")
  keep <- file.path(target, c("aarch64-pc-windows-msvc", "release"))
  for (d in c(drop, keep)) dir.create(d, recursive = TRUE)
  # A build with a system Rust and Tauri CLI never makes the cache folder.
  unlink(root, recursive = TRUE)

  expect_message(removed <- cache_remove("cargo-target", "2.13.0", "win", "x64"),
                 "Removed Cargo build cache 2.13.0 (win/x64) from cache", fixed = TRUE)
  expect_true(removed)
  expect_false(dir.exists(drop))
  expect_true(all(dir.exists(keep)))
  expect_message(removed <- cache_remove("cargo-target", "2.13.0", "win", "x64"),
                 "Not found in cache")
  expect_false(removed)
})

test_that("cache_remove deletes one Tauri CLI version and needs platform and arch", {
  root <- local_cache_root()
  drop <- file.path(root, "tauri-cli", "linux", "x64", "2.13.0")
  dir.create(drop, recursive = TRUE)
  expect_error(cache_remove("rust", "1.100.1"), "platform",
               class = "shinytauri_cache_target_required")
  expect_true(cache_remove("tauri-cli", "2.13.0", "linux", "x64"))
  expect_false(dir.exists(drop))
})

test_that("cache_remove refuses a version, platform or arch that is not one plain name", {
  root <- local_cache_root()
  clis <- file.path(root, "tauri-cli", "linux", "x64", c("2.13.0", "2.12.0"))
  for (d in clis) dir.create(d, recursive = TRUE)
  toolchain <- file.path(root, "rust", "rustup", "toolchains", "1.100.1-x86_64-unknown-linux-gnu")
  dir.create(toolchain, recursive = TRUE)

  # An empty version would name the whole linux/x64 folder, and ".." its parents.
  bad_versions <- list("", "..", "../../..", ".", "2.13.0/..", "2.13.0\\..",
                       c("2.13.0", "2.12.0"), NA_character_, NULL, 2.13)
  for (version in bad_versions) {
    for (runtime in c("r", "python", "rust", "tauri-cli", "cargo-target")) {
      expect_error(cache_remove(runtime, version, "linux", "x64"),
                   class = "shinytauri_invalid_cache_target")
    }
  }
  expect_error(cache_remove("tauri-cli", "x64", "linux", ""),
               class = "shinytauri_invalid_cache_target")
  expect_error(cache_remove("tauri-cli", "2.13.0", "..", "x64"),
               class = "shinytauri_invalid_cache_target")
  expect_error(cache_remove("r", "4.5.3", "linux", "x86_64"),
               class = "shinytauri_invalid_cache_target")
  expect_error(cache_remove("python", "3.14.6", c("linux", "mac"), "x64"),
               class = "shinytauri_invalid_cache_target")
  expect_error(cache_remove("rust", "1.100.1", "linux", c("x64", "arm64")),
               class = "shinytauri_invalid_cache_target")
  expect_true(all(dir.exists(c(clis, toolchain))))

  # A valid version that is not cached is reported, and nothing is deleted.
  expect_message(removed <- cache_remove("tauri-cli", "2.11.0", "linux", "x64"),
                 "Not found in cache")
  expect_false(removed)
  expect_true(all(dir.exists(clis)))
})

test_that("cache_clear removes only the targeted subtree, and 'all' removes every one", {
  root <- local_cache_root()
  subtrees <- c("r", "python", "rust", "tauri-cli", "cargo-target")
  for (s in subtrees) dir.create(file.path(root, s))

  cache_clear("cargo-target")
  expect_equal(sort(list.files(root)), sort(setdiff(subtrees, "cargo-target")))
  cache_clear("all")
  expect_equal(list.files(root), character(0))
  expect_error(cache_clear("nodejs"))
})

test_that("cache_clear deletes the short Windows base", {
  root <- local_cache_root()
  local_host("win", "x64")
  local <- withr::local_tempdir()
  withr::local_envvar(LOCALAPPDATA = local)
  ct <- file.path(local, "shinytauri", "ct")
  make_ct <- function() dir.create(file.path(ct, "2.13.0", "target", "release"), recursive = TRUE)
  make_ct()
  dir.create(file.path(root, "r"))

  expect_message(cache_clear("cargo-target"), "Cleared Cargo build cache", fixed = TRUE)
  expect_false(dir.exists(ct))
  # Its parent also holds the cache folder itself.
  expect_true(dir.exists(file.path(local, "shinytauri")))
  expect_true(dir.exists(file.path(root, "r")))

  # "all" clears it too, even with no cache folder.
  make_ct()
  unlink(root, recursive = TRUE)
  expect_message(cache_clear("all"), "Cleared Cargo build cache", fixed = TRUE)
  expect_false(dir.exists(ct))
})

test_that("show_config runs on a directory with a config file", {
  appdir <- tempfile("app-")
  on.exit(unlink(appdir, recursive = TRUE), add = TRUE)
  dir.create(appdir)
  writeLines("from shiny import App", file.path(appdir, "app.py"))
  init_config(appdir, verbose = FALSE)

  expect_no_error(show_config(appdir))
})
