# Downloads rustup-init 1.29.3, Rust 1.100.1 (minimal profile, two targets) and the
# Tauri CLI 2.13.0 into a temporary cache, and runs them. Off unless asked for.
test_that("install_rust and install_tauri_cli install a toolchain that works", {
  skip_on_cran()
  skip_if_not(identical(Sys.getenv("SHINYTAURI_TEST_INSTALL"), "true"),
              "Set SHINYTAURI_TEST_INSTALL=true to run the real install")
  root <- withr::local_tempdir()
  local_mocked_bindings(cache_dir = function(create = TRUE) root)

  install_rust(arch = c("arm64", "x64"), use_system_rustup = FALSE, verbose = FALSE)
  rust <- rust_toolchain()
  expect_equal(rust$source, "managed")
  expect_equal(rust_toolchain_probe(rust)$rustc, SHINYTAURI_DEFAULTS$runtime_versions$rust)
  expect_no_error(validate_rust_toolchain(rust_target_triple(arch = c("arm64", "x64"))))

  cli <- install_tauri_cli(method = "binary", verbose = FALSE)
  expect_equal(tauri_cli_version(cli), SHINYTAURI_DEFAULTS$tauri_toolchain$cli)
})
