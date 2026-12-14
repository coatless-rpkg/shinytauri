test_that("validate_rust_toolchain returns what it found", {
  local_host("mac", "arm64")
  local_fake_toolchain()
  res <- validate_rust_toolchain()
  expect_equal(res[c("source", "toolchain", "version", "cargo_version", "targets")],
               list(source = "managed", toolchain = "1.100.1-aarch64-apple-darwin",
                    version = "1.100.1", cargo_version = "1.100.1", targets = "aarch64-apple-darwin"))
})

test_that("validate_rust_toolchain classes each problem", {
  local_host("mac", "arm64")
  local_fake_toolchain(source = NULL)
  expect_error(validate_rust_toolchain(), class = "shinytauri_rust_not_found")
  local_fake_toolchain(rustc = "1.93.1")
  expect_error(validate_rust_toolchain(), class = "shinytauri_rust_too_old")
  local_fake_toolchain(rustc = NULL)
  expect_error(validate_rust_toolchain(), class = "shinytauri_rust_not_found")
  local_fake_toolchain()
  expect_error(validate_rust_toolchain("x86_64-apple-darwin"), class = "shinytauri_rust_target_missing")
  local_fake_toolchain(source = "path")
  expect_error(validate_rust_toolchain(config = list(rust = list(version = "1.95.0"))),
               class = "shinytauri_rust_not_found")
  expect_no_error(validate_rust_toolchain(config = list(rust = list(version = "1.100.1"))))
})

test_that("validate_rust_toolchain explains how to fix each problem", {
  local_host("mac", "arm64")
  local_fake_toolchain(source = NULL)
  expect_snapshot(validate_rust_toolchain(), error = TRUE)
  local_fake_toolchain(source = "rustup", toolchain = "1.95.0", installed = FALSE)
  expect_snapshot(validate_rust_toolchain(config = list(rust = list(version = "1.95.0"))), error = TRUE)
  local_fake_toolchain(rustc = "1.90.0", source = "rustup", toolchain = "stable-aarch64-apple-darwin")
  expect_snapshot(validate_rust_toolchain(), error = TRUE)
  local_fake_toolchain()
  expect_snapshot(validate_rust_toolchain(c("aarch64-apple-darwin", "x86_64-apple-darwin")), error = TRUE)
  local_fake_toolchain(source = "rustup", toolchain = "stable-aarch64-apple-darwin")
  expect_snapshot(validate_rust_toolchain("x86_64-apple-darwin"), error = TRUE)
  local_fake_toolchain(source = "path")
  expect_snapshot(validate_rust_toolchain("x86_64-apple-darwin"), error = TRUE)
  local_fake_toolchain(source = "rustup", toolchain = "stable-aarch64-apple-darwin", installed = FALSE)
  expect_snapshot(validate_rust_toolchain(), error = TRUE)
})

test_that("with rust.version set, each fix installs that toolchain, not the pin", {
  local_host("mac", "arm64")
  cfg <- list(rust = list(version = "1.99.0"))
  fix <- 'install_rust(version = "1.99.0")'
  local_fake_toolchain(source = NULL)
  expect_error(validate_rust_toolchain(config = cfg), fix, fixed = TRUE,
               class = "shinytauri_rust_not_found")
  # Only the pin is in the cache: the cache's rustup lacks 1.99.0.
  local_fake_toolchain(source = "managed", toolchain = "1.99.0-aarch64-apple-darwin", installed = FALSE)
  expect_error(validate_rust_toolchain(config = cfg), fix, fixed = TRUE,
               class = "shinytauri_rust_not_found")
  local_fake_toolchain(rustc = "1.99.0", toolchain = "1.99.0-aarch64-apple-darwin")
  expect_error(validate_rust_toolchain("x86_64-apple-darwin", config = cfg),
               'install_rust(version = "1.99.0", arch = "x64")', fixed = TRUE,
               class = "shinytauri_rust_target_missing")
  local_fake_toolchain(rustc = "1.90.0", toolchain = "1.90.0-aarch64-apple-darwin")
  expect_error(validate_rust_toolchain(config = list(rust = list(version = "1.90.0"))),
               "Set rust.version to 1.94.0 or newer", fixed = TRUE,
               class = "shinytauri_rust_too_old")
})

test_that("validate_tauri_cli accepts a Tauri 2 CLI and names the fix otherwise", {
  local_fake_toolchain()
  expect_equal(validate_tauri_cli(), list(path = "/fake/cargo-tauri", version = "2.13.0"))
  local_fake_toolchain(cli = NULL)
  expect_error(validate_tauri_cli(), class = "shinytauri_tauri_cli_not_found")
  local_fake_toolchain(cli = "1.6.3")
  expect_error(validate_tauri_cli(), class = "shinytauri_tauri_cli_incompatible")
  expect_snapshot(validate_tauri_cli(), error = TRUE)
  local_mocked_bindings(tauri_cli_executable = function(version = NULL) "/fake/cargo-tauri",
                        tauri_cli_version = function(path) NULL)
  expect_error(validate_tauri_cli(), class = "shinytauri_tauri_cli_incompatible")
})

test_that("validate_platform_build_tools checks this platform's tools", {
  local_mocked_bindings(xcode_clt_path = function() "/Library/Developer/CommandLineTools")
  expect_equal(validate_platform_build_tools("mac")$tool, "Xcode Command Line Tools")
  local_mocked_bindings(xcode_clt_path = function() NULL)
  expect_error(validate_platform_build_tools("mac"), class = "shinytauri_xcode_missing")

  local_mocked_bindings(find_msvc = function(...) "C:\\BuildTools")
  expect_equal(validate_platform_build_tools("win", arch = "x64")$tool, "Microsoft C++ Build Tools at C:\\BuildTools")
  local_mocked_bindings(find_msvc = function(...) NULL)
  expect_error(validate_platform_build_tools("win"), class = "shinytauri_msvc_missing")

  local_mocked_bindings(check_linux_build_deps = function(...) list(
    family = "apt", missing = c("webkit", "rsvg"), optional_missing = character(0),
    hint = "sudo apt install libwebkit2gtk-4.1-dev librsvg2-dev", optional_hint = NULL,
    requirements = c("webkit2gtk-4.1 >= 2.40", "librsvg-2.0")
  ))
  expect_error(validate_platform_build_tools("linux"), class = "shinytauri_linux_deps_missing")
  expect_snapshot(validate_platform_build_tools("linux"), error = TRUE)
})

test_that("validate_rust_toolchain names the fix for the problems the other snapshots skip", {
  local_host("mac", "arm64")
  local_fake_toolchain(source = "rustup", toolchain = NULL, installed = FALSE)
  expect_snapshot(validate_rust_toolchain(), error = TRUE)
  local_fake_toolchain(rustc = NULL)
  expect_snapshot(validate_rust_toolchain(config = list(rust = list(version = "1.100.1"))), error = TRUE)
  local_fake_toolchain(targets = character(0))
  expect_snapshot(validate_rust_toolchain(c("aarch64-apple-darwin", "x86_64-apple-darwin")), error = TRUE)
  local_fake_toolchain(source = "path")
  expect_snapshot(validate_rust_toolchain(config = list(rust = list(version = "1.99.0"))), error = TRUE)
  expect_snapshot(validate_rust_toolchain("x86_64-apple-darwin",
                                          config = list(rust = list(version = "1.100.1"))), error = TRUE)
  local_fake_toolchain(rustc = "1.90.0", source = "path")
  expect_snapshot(validate_rust_toolchain(), error = TRUE)
})

test_that("validate_rust_toolchain stops when cargo --version fails", {
  local_host("mac", "arm64")
  local_fake_toolchain()
  local_mocked_bindings(rust_toolchain_probe = function(rust) {
    list(rustc = "1.100.1", cargo = NULL, targets = "aarch64-apple-darwin")
  })
  cnd <- expect_error(validate_rust_toolchain(), "cargo --version", class = "shinytauri_rust_not_found")
  expect_match(cnd$body[["i"]], "Install a working copy with: `shinytauri::install_rust()`", fixed = TRUE)
  cnd <- expect_error(validate_rust_toolchain(config = list(rust = list(version = "1.100.1"))),
                      class = "shinytauri_rust_not_found")
  expect_match(cnd$body[["i"]], 'shinytauri::install_rust(version = "1.100.1")', fixed = TRUE)
})

test_that("a Rust on PATH matches rust.version in the components it gives", {
  local_host("mac", "arm64")
  local_fake_toolchain(source = "path")
  expect_no_error(validate_rust_toolchain(config = list(rust = list(version = "1.100"))))
  expect_no_error(validate_rust_toolchain(config = list(rust = list(version = "stable"))))
  expect_error(validate_rust_toolchain(config = list(rust = list(version = "1.99"))),
               class = "shinytauri_rust_not_found")
})

test_that("validate_tauri_cli names the fix for a missing or silent CLI", {
  local_fake_toolchain(cli = NULL)
  expect_snapshot(validate_tauri_cli(), error = TRUE)
  local_mocked_bindings(tauri_cli_executable = function(version = NULL) "/fake/cargo-tauri",
                        tauri_cli_version = function(path) NULL)
  expect_snapshot(validate_tauri_cli(), error = TRUE)
})

test_that("validate_platform_build_tools names the fix on each platform", {
  local_mocked_bindings(
    xcode_clt_path = function() NULL,
    find_msvc = function(...) NULL,
    check_linux_build_deps = function(...) list(
      family = NA_character_, missing = "webkit", optional_missing = character(0),
      hint = NULL, optional_hint = NULL, requirements = "webkit2gtk-4.1 >= 2.40"
    )
  )
  expect_snapshot(validate_platform_build_tools("mac"), error = TRUE)
  expect_snapshot(validate_platform_build_tools("win"), error = TRUE)
  expect_snapshot(validate_platform_build_tools("linux"), error = TRUE)
})

test_that("a missing optional Linux package does not fail the check", {
  local_mocked_bindings(check_linux_build_deps = function(...) list(
    family = "apt", missing = character(0), optional_missing = "appindicator",
    hint = NULL, optional_hint = "sudo apt install libayatana-appindicator3-dev",
    requirements = character(0)
  ))
  expect_equal(validate_platform_build_tools("linux"), list(platform = "linux", tool = "Linux packages"))
})

# --- Windows on ARM64 needs clang ---

# Unset every variable find_arm64_clang() reads.
local_no_cc <- function(env = parent.frame()) {
  withr::local_envvar(c("CC_aarch64-pc-windows-msvc" = NA, CC_aarch64_pc_windows_msvc = NA,
                        HOST_CC = NA, TARGET_CC = NA, CC = NA), .local_envir = env)
}

# find_arm64_clang() with Sys.which("clang") giving `on_path`.
clang_finder <- function(on_path = "") {
  find <- find_arm64_clang
  mockery::stub(find, "Sys.which", function(...) c(clang = on_path))
  find
}

test_that("Windows ARM64 needs clang", {
  local_no_cc()
  expect_null(clang_finder("")(host_arch = "arm64"))
  expect_null(clang_finder("")(host_arch = "x64"))

  local_mocked_bindings(find_msvc = function(...) "C:\\BuildTools",
                        find_arm64_clang = function(...) NULL)
  cnd <- expect_error(validate_platform_build_tools("win", arch = "arm64"),
                      class = "shinytauri_clang_missing")
  msg <- cli::ansi_strip(conditionMessage(cnd))
  expect_match(msg, "clang is required to build for Windows on ARM64 but was not found", fixed = TRUE)
  expect_match(msg, "Add Visual Studio's", fixed = TRUE)
  expect_match(msg, "VC\\Tools\\Llvm\\x64\\bin", fixed = TRUE)
  expect_match(msg, "ARM64\\bin", fixed = TRUE)
  expect_match(msg, "folder to PATH, or install LLVM with its add-to-PATH option.", fixed = TRUE)
  expect_snapshot(validate_platform_build_tools("win", arch = "arm64"), error = TRUE)
})

test_that("clang on PATH or in CC passes", {
  local_no_cc()
  expect_equal(clang_finder("C:/LLVM/bin/clang.exe")(host_arch = "arm64"), "C:/LLVM/bin/clang.exe")
  withr::local_envvar(CC_aarch64_pc_windows_msvc = "C:/LLVM/bin/clang.exe")
  expect_equal(clang_finder("")(host_arch = "x64"), "C:/LLVM/bin/clang.exe")

  local_mocked_bindings(find_msvc = function(...) "C:\\BuildTools",
                        find_arm64_clang = function(...) "C:/LLVM/bin/clang.exe")
  expect_equal(validate_platform_build_tools("win", arch = "arm64"),
               list(platform = "win", tool = "Microsoft C++ Build Tools at C:\\BuildTools"))
})

test_that("clang-cl does not count, and the first set variable decides", {
  local_no_cc()
  find <- clang_finder("")
  withr::local_envvar(CC = "clang-cl")
  expect_null(find(host_arch = "arm64"))
  withr::local_envvar(CC = "C:/LLVM/bin/clang-cl.exe")
  expect_null(find(host_arch = "arm64"))
  withr::local_envvar(c("CC_aarch64-pc-windows-msvc" = "cl.exe", CC = "clang"))
  expect_null(find(host_arch = "arm64"))
  withr::local_envvar(c("CC_aarch64-pc-windows-msvc" = NA))
  expect_equal(find(host_arch = "arm64"), "clang")
})

test_that("HOST_CC counts on an ARM64 host, TARGET_CC on an x64 host", {
  local_no_cc()
  find <- clang_finder("")
  withr::local_envvar(HOST_CC = "clang")
  expect_equal(find(host_arch = "arm64"), "clang")
  expect_null(find(host_arch = "x64"))
  withr::local_envvar(HOST_CC = NA, TARGET_CC = "clang")
  expect_equal(find(host_arch = "x64"), "clang")
  expect_null(find(host_arch = "arm64"))
  # Each comes before CC.
  withr::local_envvar(TARGET_CC = "cl.exe", CC = "clang")
  expect_null(find(host_arch = "x64"))
  expect_equal(find(host_arch = "arm64"), "clang")
})

test_that("Windows x64 needs no clang", {
  local_mocked_bindings(find_msvc = function(...) "C:\\BuildTools",
                        xcode_clt_path = function() "/Library/Developer/CommandLineTools",
                        find_arm64_clang = function(...) stop("clang was looked for"))
  expect_equal(validate_platform_build_tools("win", arch = "x64")$tool,
               "Microsoft C++ Build Tools at C:\\BuildTools")
  # Nor does an ARM64 Mac.
  expect_no_error(validate_platform_build_tools("mac", arch = "arm64"))
})

test_that("a two-arch Windows build checks clang too", {
  local_mocked_bindings(find_msvc = function(...) "C:\\BuildTools",
                        find_arm64_clang = function(...) NULL)
  expect_error(validate_platform_build_tools("win", arch = c("x64", "arm64")),
               class = "shinytauri_clang_missing")
})

test_that("build_tauri_app checks the build tools for every target arch", {
  local_fake_tauri_build("win", "x64")
  seen <- new.env()
  local_mocked_bindings(validate_platform_build_tools = function(...) {
    seen$args <- list(...)
    invisible(list(platform = "win", tool = "Microsoft C++ Build Tools at C:\\BuildTools"))
  })
  out <- file.path(withr::local_tempdir(), "out")
  build_tauri_app(local_stub_app(), out, runtime_strategy = "system", platform = "win",
                  arch = c("x64", "arm64"), verbose = FALSE)
  expect_equal(seen$args, list("win", arch = c("x64", "arm64"), tray = FALSE))
})
