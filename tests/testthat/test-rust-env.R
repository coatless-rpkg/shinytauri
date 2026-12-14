test_that("rust_target_triple maps each platform and architecture", {
  expect_equal(rust_target_triple("mac", c("arm64", "x64")),
               c("aarch64-apple-darwin", "x86_64-apple-darwin"))
  expect_equal(rust_target_triple("win", c("x64", "arm64")),
               c("x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"))
  expect_equal(rust_target_triple("linux", c("x64", "arm64")),
               c("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"))
  expect_error(rust_target_triple("mac", "ia32"), class = "shinytauri_unsupported_target")
})

test_that("split_toolchain_name inverts rust_target_triple", {
  for (platform in c("mac", "win", "linux")) {
    for (arch in c("x64", "arm64")) {
      triple <- rust_target_triple(platform, arch)
      expect_equal(split_toolchain_name(paste0("1.100.1-", triple)),
                   list(channel = "1.100.1", platform = platform, arch = arch))
      expect_null(split_toolchain_name(triple)$channel)
    }
  }
  expect_equal(split_toolchain_name("stable-aarch64-apple-darwin")$channel, "stable")
  expect_null(split_toolchain_name("stable-x86_64-unknown-linux-musl"))
  expect_null(split_toolchain_name("downloads"))
})

test_that("rust_toolchain prefers the pinned toolchain that shinytauri installed", {
  local_host("mac", "arm64")
  root <- local_cache_root()
  fake_toolchain(root, "1.99.0-aarch64-apple-darwin")
  fake_toolchain(root, "1.100.1-aarch64-apple-darwin")
  local_mocked_bindings(find_system_rustup = function() stop("must not look for a system rustup"))

  rust <- rust_toolchain()
  home <- file.path(root, "rust")
  expect_equal(rust$source, "managed")
  expect_equal(rust$toolchain, "1.100.1-aarch64-apple-darwin")
  expect_same_path(rust$bin_dir, file.path(home, "rustup", "toolchains", "1.100.1-aarch64-apple-darwin", "bin"))
  expect_same_path(rust$rustup_home, file.path(home, "rustup"))
  expect_same_path(rust$cargo_home, file.path(home, "cargo"))
})

test_that("rust_toolchain otherwise takes the newest cached toolchain for this host", {
  local_host("mac", "arm64")
  root <- local_cache_root()
  fake_toolchain(root, "1.98.1-aarch64-apple-darwin")
  fake_toolchain(root, "1.99.0-aarch64-apple-darwin")
  fake_toolchain(root, "1.101.0-x86_64-apple-darwin")
  fake_toolchain(root, "stable-aarch64-apple-darwin")
  expect_equal(rust_toolchain()$toolchain, "1.99.0-aarch64-apple-darwin")
  expect_equal(rust_toolchain("stable")$toolchain, "stable-aarch64-apple-darwin")
})

test_that("without a cached toolchain, rust_toolchain asks the system rustup", {
  local_host("mac", "arm64")
  local_cache_root()
  bins <- c("stable-aarch64-apple-darwin" = "/fake/stable/bin")
  local_mocked_bindings(
    find_system_rustup = function() "/fake/rustup",
    rustup_default_toolchain = function(rustup) "stable-aarch64-apple-darwin",
    rustup_toolchain_bin = function(rustup, toolchain) {
      if (toolchain %in% names(bins)) bins[[toolchain]] else NULL
    }
  )

  rust <- rust_toolchain()
  expect_equal(rust[c("source", "toolchain", "bin_dir", "rustup")],
               list(source = "rustup", toolchain = "stable-aarch64-apple-darwin",
                    bin_dir = "/fake/stable/bin", rustup = "/fake/rustup"))
  expect_null(rust$rustup_home)

  # Once the pin is installed in that rustup, it wins over the default.
  bins <- c(bins, "1.100.1" = "/fake/pinned/bin")
  expect_equal(rust_toolchain()$toolchain, "1.100.1")

  # A configured toolchain that rustup lacks is reported, not replaced.
  missing <- rust_toolchain("1.95.0")
  expect_equal(missing$toolchain, "1.95.0")
  expect_null(missing$bin_dir)
})

test_that("a configured toolchain missing from the cache is reported against the cache's rustup", {
  local_host("mac", "arm64")
  root <- local_cache_root()
  fake_toolchain(root, "1.100.1-aarch64-apple-darwin")
  dir.create(file.path(root, "rust", "cargo", "bin"), recursive = TRUE)
  file.create(file.path(root, "rust", "cargo", "bin", "rustup"))
  local_mocked_bindings(find_system_rustup = function() NULL)

  rust <- rust_toolchain("1.99.0")
  expect_equal(rust$source, "managed")
  expect_equal(rust$toolchain, "1.99.0-aarch64-apple-darwin")
  expect_null(rust$bin_dir)
  expect_same_path(rust$rustup_home, file.path(root, "rust", "rustup"))
})

test_that("a system rustup whose default is not installed gives way to Rust on PATH", {
  local_host("mac", "arm64")
  local_cache_root()
  bin <- withr::local_tempdir()
  fake_exe(bin, "cargo")
  fake_exe(bin, "rustc")
  withr::local_envvar(PATH = bin)
  local_mocked_bindings(
    find_system_rustup = function() "/fake/rustup",
    rustup_default_toolchain = function(rustup) "stable-aarch64-apple-darwin",
    rustup_toolchain_bin = function(rustup, toolchain) NULL
  )
  expect_equal(rust_toolchain()$source, "path")

  # With nothing on PATH either, the rustup and its missing default are reported.
  withr::local_envvar(PATH = withr::local_tempdir())
  rust <- rust_toolchain()
  expect_equal(rust$source, "rustup")
  expect_equal(rust$toolchain, "stable-aarch64-apple-darwin")
  expect_null(rust$bin_dir)
})

# rust_toolchain() with only `dir` on PATH and `rustup` as the system rustup,
# which has neither the pin nor its default
rust_toolchain_beside <- function(dir, rustup) {
  withr::local_envvar(PATH = dir)
  local_mocked_bindings(
    find_system_rustup = function() rustup,
    rustup_default_toolchain = function(rustup) "stable-aarch64-apple-darwin",
    rustup_toolchain_bin = function(rustup, toolchain) NULL
  )
  rust_toolchain()[c("source", "toolchain", "bin_dir", "rustup")]
}

test_that("the system rustup's own proxies on PATH are not Rust on PATH", {
  local_host("mac", "arm64")
  local_cache_root()
  not_installed <- function(rustup) {
    list(source = "rustup", toolchain = "stable-aarch64-apple-darwin", bin_dir = NULL, rustup = rustup)
  }

  # rustup-init hard-links its proxies to rustup.
  bin <- withr::local_tempdir()
  rustup <- fake_binary(bin, "rustup")
  for (tool in c("cargo", "rustc")) {
    expect_true(file.link(rustup, file.path(bin, sub("rustup", tool, basename(rustup)))))
  }
  expect_equal(rust_toolchain_beside(bin, rustup), not_installed(rustup))

  # Homebrew's rustup puts wrapper scripts beside its own.
  bin <- withr::local_tempdir()
  rustup <- fake_exe(bin, "rustup")
  fake_exe(bin, "cargo")
  fake_exe(bin, "rustc")
  expect_equal(rust_toolchain_beside(bin, rustup), not_installed(rustup))

  # A compiled cargo beside rustup is a Rust of its own.
  bin <- withr::local_tempdir()
  rustup <- fake_binary(bin, "rustup")
  fake_binary(bin, "cargo")
  fake_binary(bin, "rustc")
  rust <- rust_toolchain_beside(bin, rustup)
  expect_equal(rust$source, "path")
  expect_same_path(rust$bin_dir, bin)
})

test_that("symlinks to the system rustup are not Rust on PATH, but symlinks to another cargo are", {
  skip_on_os("windows")
  local_host("mac", "arm64")
  local_cache_root()

  # Arch's and Debian's rustup packages symlink /usr/bin/cargo to rustup.
  bin <- withr::local_tempdir()
  rustup <- fake_binary(bin, "rustup")
  for (tool in c("cargo", "rustc")) expect_true(file.symlink("rustup", file.path(bin, tool)))
  rust <- rust_toolchain_beside(bin, rustup)
  expect_equal(rust$source, "rustup")
  expect_null(rust$bin_dir)

  # Homebrew links its rustup and the rust formula's cargo into one directory.
  keg <- withr::local_tempdir()
  formula <- withr::local_tempdir()
  bin <- withr::local_tempdir()
  expect_true(file.symlink(fake_exe(keg, "rustup"), file.path(bin, "rustup")))
  for (tool in c("cargo", "rustc")) {
    expect_true(file.symlink(fake_binary(formula, tool), file.path(bin, tool)))
  }
  rust <- rust_toolchain_beside(bin, file.path(bin, "rustup"))
  expect_equal(rust$source, "path")
  expect_same_path(rust$bin_dir, bin)
})

test_that("rust_toolchain uses cargo and rustc on PATH when there is no rustup", {
  local_cache_root()
  bin <- withr::local_tempdir()
  fake_exe(bin, "cargo")
  fake_exe(bin, "rustc")
  withr::local_envvar(PATH = bin)
  local_mocked_bindings(find_system_rustup = function() NULL)

  rust <- rust_toolchain()
  expect_equal(rust$source, "path")
  expect_null(rust$toolchain)
  expect_same_path(rust$bin_dir, bin)
})

test_that("rust_toolchain is NULL when there is no Rust at all", {
  local_cache_root()
  withr::local_envvar(PATH = withr::local_tempdir())
  local_mocked_bindings(find_system_rustup = function() NULL)
  expect_null(rust_toolchain())
})

test_that("find_system_rustup looks on PATH, then in CARGO_HOME", {
  cargo_home <- withr::local_tempdir()
  withr::local_envvar(PATH = withr::local_tempdir(), CARGO_HOME = cargo_home)
  expect_null(find_system_rustup())
  dir.create(file.path(cargo_home, "bin"))
  rustup <- fake_exe(file.path(cargo_home, "bin"), "rustup")
  expect_same_path(find_system_rustup(), rustup)
})

test_that("rustup_default_toolchain reads the first word of `rustup default`", {
  # rustup 1.29.3 prints this, status 0, even when stable is not installed.
  mockery::stub(rustup_default_toolchain, "run_command_safe", function(...) {
    list(status = 0L, stdout = "stable-aarch64-apple-darwin (default)\n", stderr = "")
  })
  expect_equal(rustup_default_toolchain("/fake/rustup"), "stable-aarch64-apple-darwin")
  # A rustup that reports no default (1.29.3 itself never does, even after `rustup default none`).
  mockery::stub(rustup_default_toolchain, "run_command_safe", function(...) {
    list(status = 1L, stdout = "", stderr = "error: no default toolchain is configured")
  })
  expect_null(rustup_default_toolchain("/fake/rustup"))
})

test_that("rustup_toolchain_bin asks rustup where cargo is, without auto-installing", {
  run <- mockery::mock(
    list(status = 0L, stdout = "/home/u/.rustup/toolchains/1.100.1-x/bin/cargo\n", stderr = ""),
    list(status = 1L, stdout = "", stderr = "error: toolchain '1.95.0-x' is not installed")
  )
  mockery::stub(rustup_toolchain_bin, "run_command_safe", run)
  expect_equal(rustup_toolchain_bin("/fake/rustup", "1.100.1"), "/home/u/.rustup/toolchains/1.100.1-x/bin")
  expect_null(rustup_toolchain_bin("/fake/rustup", "1.95.0"))
  call <- mockery::mock_args(run)[[1]]
  expect_equal(call[[2]], c("which", "cargo", "--toolchain", "1.100.1"))
  expect_equal(call$env[["RUSTUP_AUTO_INSTALL"]], "0")
})

test_that("parse_semver takes the first x.y.z", {
  expect_equal(parse_semver("rustc 1.101.0-nightly (a1b2c3 2026-11-30)"), "1.101.0")
  expect_equal(parse_semver("tauri-cli 2.13.0\n"), "2.13.0")
  expect_null(parse_semver("command not found"))
})

test_that("rust_executable finds a tool in the toolchain's bin directory", {
  bin <- withr::local_tempdir()
  cargo <- fake_exe(bin, "cargo")
  rust <- list(source = "path", toolchain = NULL, bin_dir = bin)
  expect_same_path(rust_executable("cargo", rust), cargo)
  expect_null(rust_executable("rustfmt", rust))
  expect_null(rust_executable("cargo", NULL))
})

test_that("rust_toolchain_probe reads the versions and the installed targets", {
  sysroot <- withr::local_tempdir()
  for (target in c("x86_64-apple-darwin", "aarch64-apple-darwin")) {
    dir.create(file.path(sysroot, "lib", "rustlib", target, "lib"), recursive = TRUE)
  }
  dir.create(file.path(sysroot, "lib", "rustlib", "etc"))
  mockery::stub(rust_toolchain_probe, "run_command_safe", function(command, args, ...) {
    tool <- sub("\\.exe$", "", basename(command))
    out <- if (identical(args, c("--print", "sysroot"))) paste0(sysroot, "\n")
           else if (tool == "rustc") "rustc 1.100.1 (20ddd0171 2026-11-25) (Homebrew)\n"
           else "cargo 1.100.1 (3acc79c0c 2026-11-05)\n"
    list(status = 0L, stdout = out, stderr = "")
  })
  probe <- rust_toolchain_probe(list(source = "path", toolchain = NULL, bin_dir = "/opt/bin"))
  expect_equal(probe, list(rustc = "1.100.1", cargo = "1.100.1",
                           targets = c("aarch64-apple-darwin", "x86_64-apple-darwin")))
})

test_that("rust_toolchain_probe runs a Rust on PATH from its bin_dir with rustup auto-install off", {
  # A rustup proxy whose toolchain is missing fails instead of downloading it.
  run <- mockery::mock(
    list(status = 1L, stdout = "", stderr = "error: toolchain 'stable-x' is not installed"),
    cycle = TRUE
  )
  mockery::stub(rust_toolchain_probe, "run_command_safe", run)
  probe <- rust_toolchain_probe(list(source = "path", toolchain = NULL, bin_dir = "/opt/bin"))
  expect_equal(probe, list(rustc = NULL, cargo = NULL, targets = character(0)))
  calls <- mockery::mock_args(run)
  expect_length(calls, 3)
  for (call in calls) {
    expect_same_path(dirname(call[[1]]), "/opt/bin")
    expect_equal(call$env[["RUSTUP_AUTO_INSTALL"]], "0")
  }
})

test_that("rust_subprocess_env puts the toolchain first on PATH, even when it is already later on it", {
  sep <- .Platform$path.sep
  withr::local_envvar(PATH = paste("/usr/local/bin", "/tc/bin", "/usr/bin", sep = sep))
  env <- rust_subprocess_env(list(source = "rustup", toolchain = "1.100.1", bin_dir = "/tc/bin"))
  expect_true("current" %in% env)
  expect_equal(strsplit(env[["PATH"]], sep, fixed = TRUE)[[1]],
               c("/tc/bin", "/usr/local/bin", "/usr/bin"))
  expect_equal(env[["RUSTUP_TOOLCHAIN"]], "1.100.1")
  expect_equal(env[["RUSTUP_AUTO_INSTALL"]], "0")
  expect_false(any(c("RUSTUP_HOME", "CARGO_HOME", "CARGO_TARGET_DIR") %in% names(env)))
})

test_that("rust_subprocess_env passes the cache's homes and the target dir", {
  env <- rust_subprocess_env(
    list(source = "managed", toolchain = "1.100.1-aarch64-apple-darwin",
         bin_dir = "/c/rust/rustup/toolchains/1.100.1-aarch64-apple-darwin/bin",
         rustup_home = "/c/rust/rustup", cargo_home = "/c/rust/cargo"),
    target_dir = "/c/cargo-target/2.13.0/aarch64-apple-darwin"
  )
  expect_equal(env[["RUSTUP_HOME"]], "/c/rust/rustup")
  expect_equal(env[["CARGO_HOME"]], "/c/rust/cargo")
  expect_equal(env[["CARGO_TARGET_DIR"]], "/c/cargo-target/2.13.0/aarch64-apple-darwin")
})

test_that("rust_subprocess_env names no toolchain for a Rust on PATH, still turns off rustup auto-install, and adds no empty PATH entry", {
  withr::local_envvar(PATH = "")
  env <- rust_subprocess_env(list(source = "path", toolchain = NULL, bin_dir = "/opt/bin"))
  expect_equal(env[["PATH"]], "/opt/bin")
  expect_false("RUSTUP_TOOLCHAIN" %in% names(env))
  # That cargo may be a proxy of a rustup that rust_toolchain() cannot see.
  expect_equal(env[["RUSTUP_AUTO_INSTALL"]], "0")
})

test_that("rust_subprocess_env lets rust-objcopy find its library on macOS", {
  skip_on_os("windows")
  toolchain <- as.character(fs::path(withr::local_tempdir()))
  dir.create(file.path(toolchain, "lib"))
  rust <- list(source = "rustup", toolchain = "1.100.1", bin_dir = file.path(toolchain, "bin"))
  withr::local_envvar(DYLD_FALLBACK_LIBRARY_PATH = NA)
  local_host("mac")
  expect_false("DYLD_FALLBACK_LIBRARY_PATH" %in% names(rust_subprocess_env(rust)))

  file.create(file.path(toolchain, "lib", "libLLVM.dylib"))
  expect_equal(rust_subprocess_env(rust)[["DYLD_FALLBACK_LIBRARY_PATH"]],
               paste0(file.path(toolchain, "lib"), ":/usr/local/lib:/usr/lib"))
  withr::local_envvar(DYLD_FALLBACK_LIBRARY_PATH = "/opt/R/lib")
  expect_equal(rust_subprocess_env(rust)[["DYLD_FALLBACK_LIBRARY_PATH"]],
               paste0(file.path(toolchain, "lib"), ":/opt/R/lib"))

  local_host("linux")
  expect_false("DYLD_FALLBACK_LIBRARY_PATH" %in% names(rust_subprocess_env(rust)))
})

test_that("rust_subprocess_env is NULL without a usable toolchain", {
  expect_null(rust_subprocess_env(NULL))
  expect_null(rust_subprocess_env(list(source = "rustup", toolchain = "1.95.0", bin_dir = NULL)))
})

test_that("cargo_target_dir keys the shared target dir by Tauri version and target", {
  root <- local_cache_root()
  local_host("mac", "arm64")
  expect_same_path(cargo_target_dir("2.13.0", "aarch64-apple-darwin"),
                   file.path(root, "cargo-target", "2.13.0", "aarch64-apple-darwin", "target"))
  expect_false(dir.exists(file.path(root, "cargo-target")))
})

test_that("cargo_target_dir uses the short Windows base", {
  root <- local_cache_root()
  local_host("win", "x64")
  local <- withr::local_tempdir()
  withr::local_envvar(LOCALAPPDATA = local)
  # No triple level: cargo keeps each target's output in target/<triple>.
  for (triple in c("x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc")) {
    expect_same_path(cargo_target_dir("2.13.0", triple),
                     file.path(local, "shinytauri", "ct", "2.13.0", "target"))
  }
  expect_false(dir.exists(file.path(local, "shinytauri")))

  # Without LOCALAPPDATA, the folder inside the cache.
  withr::local_envvar(LOCALAPPDATA = NA)
  expect_same_path(cargo_target_dir("2.13.0", "x86_64-pc-windows-msvc"),
                   file.path(root, "cargo-target", "2.13.0", "x86_64-pc-windows-msvc", "target"))
})
