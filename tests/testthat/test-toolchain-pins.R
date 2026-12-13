test_that("each prebuilt Tauri CLI host has a pinned SHA-256", {
  sums <- SHINYTAURI_DEFAULTS$tauri_toolchain$cli_sha256
  expect_setequal(names(sums), c(
    "aarch64-apple-darwin", "x86_64-apple-darwin",
    "x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"
  ))
  expect_true(all(grepl("^[0-9a-f]{64}$", sums)))
  expect_equal(sums[["aarch64-apple-darwin"]],
               "222e3bf173cb79d80075dcabdc8df6c4def0776bdcd9229893cb410c64b635f4")
})

test_that("DESCRIPTION states the Rust minimum that the code checks", {
  reqs <- utils::packageDescription("shinytauri", fields = "SystemRequirements")
  floor <- sub(".*Rust \\(>= *([0-9.]+)\\).*", "\\1", reqs)
  expect_equal(floor, RUST_MIN_VERSION)
})

test_that("the pinned Rust is at least the minimum", {
  expect_true(numeric_version(SHINYTAURI_DEFAULTS$runtime_versions$rust) >= RUST_MIN_VERSION)
})

test_that("the package pins tauri-build and the lowest Tauri it builds", {
  expect_equal(SHINYTAURI_DEFAULTS$tauri_toolchain$build, "2.8.0")
  expect_equal(TAURI_MIN_VERSION, "2.13.0")
  expect_equal(RUST_MIN_VERSION, "1.94.0")
})
