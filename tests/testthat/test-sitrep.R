# tests/testthat/test-sitrep.R
#
# Tests for the sitrep_* family of exported functions.
# Tests use verbose = FALSE to suppress console output, unless they check it.
# External system probes (python, container engine, filesystem cache, the Rust
# toolchain, the Tauri CLI and the platform build tools) are mocked so results
# are deterministic across machines.

# ---------------------------------------------------------------------------
# sitrep_tauri_dependencies
# ---------------------------------------------------------------------------

test_that("sitrep_tauri_dependencies returns new_sitrep_results structure", {
  result <- sitrep_tauri_dependencies(verbose = FALSE)
  expect_type(result, "list")
  expect_true("issues" %in% names(result))
  expect_true("recommendations" %in% names(result))
  expect_type(result$issues, "character")
  expect_type(result$recommendations, "character")
})

test_that("sitrep_tauri_dependencies has required/optional/missing fields", {
  result <- sitrep_tauri_dependencies(verbose = FALSE)
  expect_true(all(c("required", "optional",
                     "missing_required", "missing_optional") %in% names(result)))
  expect_type(result$missing_required, "character")
  expect_type(result$missing_optional, "character")
})

test_that("sitrep_tauri_dependencies finds all hard-import packages installed", {
  result <- sitrep_tauri_dependencies(verbose = FALSE)
  # All required packages in DESCRIPTION Imports must be present in the test env
  expect_equal(length(result$missing_required), 0L)
})

test_that("sitrep_tauri_dependencies required list contains cli entry", {
  result <- sitrep_tauri_dependencies(verbose = FALSE)
  expect_true("cli" %in% names(result$required))
  expect_true(isTRUE(result$required$cli$installed))
})

test_that("sitrep_tauri_dependencies checks every non-base package in Imports", {
  imports <- utils::packageDescription("shinytauri", fields = "Imports")
  imports <- trimws(sub("\\(.*$", "", strsplit(imports, ",")[[1]]))

  result <- sitrep_tauri_dependencies(verbose = FALSE)

  expect_contains(names(result$required), setdiff(imports, BASE_R_PACKAGES))
})

# ---------------------------------------------------------------------------
# sitrep_tauri_system
# ---------------------------------------------------------------------------

local_sitrep_system <- function(..., env = parent.frame()) {
  testthat::local_mocked_bindings(
    detect_current_platform = function() "mac",
    detect_current_arch = function() "arm64",
    find_python_command = function() NULL,
    detect_container_engine = function(...) NULL,
    container_engine_states = function() list(),
    cache_dir = function(create = TRUE) file.path(tempdir(), "no-such-cache"),
    .env = env
  )
  local_fake_toolchain(..., env = env)
}

test_that("sitrep_tauri_system returns new_sitrep_results structure", {
  local_sitrep_system()

  result <- sitrep_tauri_system(verbose = FALSE)

  expect_type(result, "list")
  expect_true("issues" %in% names(result))
  expect_true("recommendations" %in% names(result))
  expect_type(result$issues, "character")
  expect_type(result$recommendations, "character")
})

test_that("sitrep_tauri_system has expected extra fields", {
  local_sitrep_system()

  result <- sitrep_tauri_system(verbose = FALSE)

  expect_true(all(c("platform", "arch", "rust", "tauri_cli", "r_version") %in% names(result)))
  expect_false(any(c("node", "npm", "nodejs_local") %in% names(result)))
})

test_that("sitrep_tauri_system sets r_version from running R", {
  local_sitrep_system()

  result <- sitrep_tauri_system(verbose = FALSE)

  expect_true(nzchar(result$r_version))
  # The running R satisfies Depends (shinytauri could not load otherwise),
  # so it should not add an R-version issue
  expect_false(any(grepl("R version too old", result$issues)))
})

test_that("sitrep_tauri_system flags R older than the Depends floor", {
  local_sitrep_system()

  r_version <- NULL
  mockery::stub(sitrep_tauri_system, "getRversion", function() numeric_version(r_version))

  depends <- utils::packageDescription("shinytauri", fields = "Depends")
  r_floor <- sub(".*R \\(>= *([0-9.]+)\\).*", "\\1", depends)
  expect_match(r_floor, "^[0-9]+\\.[0-9]+\\.[0-9]+$")

  # R 4.4 cannot install shinytauri, so the report must not pass it
  r_version <- "4.4.3"
  old <- sitrep_tauri_system(verbose = FALSE)
  expect_equal(old$r_version, "4.4.3")
  expect_contains(old$issues, "R version too old")
  expect_contains(old$recommendations, paste("Update R to version", r_floor, "or higher"))

  r_version <- r_floor
  current <- sitrep_tauri_system(verbose = FALSE)
  expect_false("R version too old" %in% current$issues)
})

test_that("sitrep_tauri_system reports the Rust toolchain and the Tauri CLI", {
  local_sitrep_system()
  res <- sitrep_tauri_system(verbose = FALSE)
  expect_equal(res$rust, list(installed = TRUE, version = "1.100.1", cargo_version = "1.100.1",
                              source = "managed", toolchain = "1.100.1-aarch64-apple-darwin",
                              targets = "aarch64-apple-darwin"))
  expect_equal(res$tauri_cli, list(installed = TRUE, version = "2.13.0", path = "/fake/cargo-tauri"))
  expect_length(res$issues, 0)
})

test_that("sitrep_tauri_system flags a missing Rust and an old one", {
  local_sitrep_system(source = NULL)
  res <- sitrep_tauri_system(verbose = FALSE)
  expect_contains(res$issues, "Rust not found")
  expect_contains(res$recommendations, "Install with: shinytauri::install_rust() or from https://rustup.rs/")

  local_sitrep_system(rustc = "1.93.0")
  res <- sitrep_tauri_system(verbose = FALSE)
  expect_contains(res$issues, "Rust version too old")
  expect_contains(res$recommendations,
                  paste0("Update Rust to ", RUST_MIN_VERSION, " or newer with: shinytauri::install_rust()"))
})

test_that("a missing Tauri CLI is a recommendation, and a Tauri 1 CLI is an issue", {
  local_sitrep_system(cli = NULL)
  res <- sitrep_tauri_system(verbose = FALSE)
  expect_false(res$tauri_cli$installed)
  expect_length(res$issues, 0)
  expect_contains(res$recommendations,
                  "Install the Tauri CLI with: shinytauri::install_tauri_cli(), or let export() install it")

  local_sitrep_system(cli = "1.6.3")
  expect_contains(sitrep_tauri_system(verbose = FALSE)$issues, "Tauri CLI is not version 2")
})

test_that("a rustup without the toolchain counts as no Rust and is not probed", {
  local_sitrep_system(source = "rustup", toolchain = "stable-aarch64-apple-darwin", installed = FALSE)
  res <- sitrep_tauri_system(verbose = FALSE)
  expect_false(res$rust$installed)
  expect_null(res$rust$version)
  expect_equal(res$rust$source, "rustup")
  expect_equal(res$rust$toolchain, "stable-aarch64-apple-darwin")
  expect_contains(res$issues, "Rust not found")
})

test_that("a Tauri CLI that reports no version is an issue", {
  local_sitrep_system()
  local_mocked_bindings(tauri_cli_version = function(path) NULL)
  res <- sitrep_tauri_system(verbose = FALSE)
  expect_equal(res$tauri_cli, list(installed = TRUE, version = NULL, path = "/fake/cargo-tauri"))
  expect_equal(res$issues, "Tauri CLI did not report its version")
  expect_equal(res$recommendations,
               "Reinstall the Tauri CLI with: shinytauri::install_tauri_cli(force = TRUE)")
})

test_that("sitrep_tauri_system prints the Rust, targets and Tauri CLI lines", {
  local_sitrep_system(cli = NULL)
  msgs <- testthat::capture_messages(sitrep_tauri_system())
  expect_true(any(grepl("Rust: 1.100.1 (cargo 1.100.1, installed by shinytauri)", msgs, fixed = TRUE)))
  expect_true(any(grepl("Rust targets: aarch64-apple-darwin", msgs, fixed = TRUE)))
  expect_true(any(grepl("Tauri CLI: not installed (export() installs it)", msgs, fixed = TRUE)))
})

test_that("sitrep_tauri_system neither writes to the cache nor goes online", {
  root <- file.path(withr::local_tempdir(), "cache")
  local_mocked_bindings(
    cache_dir = function(create = TRUE) {
      if (create) dir.create(root, recursive = TRUE)
      root
    },
    find_python_command = function() NULL,
    detect_container_engine = function(...) NULL,
    container_engine_states = function() list(),
    rust_toolchain = function(version = NULL) NULL,
    tauri_cli_executable = function(version = NULL) NULL,
    crates_io_json = function(...) stop("sitreps must not go online")
  )
  # rust_managed_toolchains() and tauri_cli_list_installed() stay real: they read the cache too.
  expect_no_error(sitrep_tauri_system(verbose = FALSE))
  expect_false(dir.exists(root))
})

test_that("container_engine_states reads each engine", {
  mockery::stub(container_engine_states, "Sys.which", function(names) {
    c(docker = "/x/docker", podman = "/x/podman")[names]
  })
  rec <- new.env()
  rec$calls <- list()
  mockery::stub(container_engine_states, "processx::run",
                function(command, args, error_on_status = TRUE, timeout = Inf, ...) {
    rec$calls[[length(rec$calls) + 1L]] <- list(
      command = command, args = args, error_on_status = error_on_status, timeout = timeout
    )
    if (command == "/x/docker") list(status = 0L, stdout = "28.0.4\n") else list(status = 125L, stdout = "")
  })

  states <- container_engine_states()

  expect_equal(states, list(
    list(engine = "docker", path = "/x/docker", state = "running", version = "28.0.4"),
    list(engine = "podman", path = "/x/podman", state = "not running", version = NULL)
  ))
  expect_equal(rec$calls, list(
    list(command = "/x/docker", args = c("version", "--format", "{{.Server.Version}}"),
         error_on_status = FALSE, timeout = 10),
    list(command = "/x/podman", args = "info", error_on_status = FALSE, timeout = 10)
  ))
})

test_that("a hung engine reads as not running", {
  mockery::stub(container_engine_states, "Sys.which", function(names) {
    c(docker = "/x/docker", podman = "")[names]
  })
  mockery::stub(container_engine_states, "processx::run", function(...) {
    rlang::abort("System command timeout", class = "system_command_timeout_error")
  })

  states <- container_engine_states()

  # Podman is not on the PATH, so only Docker is listed.
  expect_length(states, 1)
  expect_equal(states[[1]]$engine, "docker")
  expect_equal(states[[1]]$state, "not running")
  expect_null(states[[1]]$version)
})

test_that("sitrep reports each engine and whether it runs", {
  local_sitrep_system()
  engines <- list(
    list(engine = "docker", path = "/x/docker", state = "running", version = "28.0.4"),
    list(engine = "podman", path = "/x/podman", state = "not running", version = NULL)
  )
  local_mocked_bindings(container_engine_states = function() engines)

  res <- sitrep_tauri_system(verbose = FALSE)
  expect_equal(res$container_engines, engines)
  expect_length(res$issues, 0)

  msgs <- testthat::capture_messages(sitrep_tauri_system())
  expect_true(any(grepl("docker: running (server 28.0.4)", msgs, fixed = TRUE)))
  expect_true(any(grepl("podman: installed, not running", msgs, fixed = TRUE)))
  expect_false(any(grepl("Docker/Podman: not found", msgs, fixed = TRUE)))

  # An engine that runs but reports no version.
  engines[[2]]$state <- "running"
  msgs <- testthat::capture_messages(sitrep_tauri_system())
  expect_true(any(grepl("podman: running\n", msgs, fixed = TRUE)))
})

test_that("an old Docker on Linux gets a warning line", {
  local_sitrep_system()
  local_host("linux")
  version <- "27.5.1"
  local_mocked_bindings(container_engine_states = function() {
    list(list(engine = "docker", path = "/x/docker", state = "running", version = version))
  })
  warned <- function() {
    msgs <- testthat::capture_messages(sitrep_tauri_system())
    any(grepl("lets other machines on the local network reach published ports", msgs, fixed = TRUE))
  }

  msgs <- testthat::capture_messages(sitrep_tauri_system())
  expect_true(any(grepl(
    "Docker 27.5.1 lets other machines on the local network reach published ports; update to 28 or newer.",
    msgs, fixed = TRUE
  )))
  expect_length(sitrep_tauri_system(verbose = FALSE)$issues, 0)

  for (version in c("v29.0.0", "unknown", "28.0.4")) {
    expect_false(warned(), label = version)
  }

  version <- "27.5.1"
  local_host("mac")
  expect_false(warned())
})

test_that("sitrep says when no engine is found", {
  local_sitrep_system()
  local_mocked_bindings(container_engine_states = function() list())

  res <- sitrep_tauri_system(verbose = FALSE)
  expect_equal(res$container_engines, list())
  expect_length(res$issues, 0)

  msgs <- testthat::capture_messages(sitrep_tauri_system())
  expect_true(any(grepl("Docker/Podman: not found (needed for container strategy)", msgs, fixed = TRUE)))
})

test_that("older_than_28 reads the major version as the wrapper does", {
  for (version in c("27.5.1", "26.1.5+dfsg1", "v27.0.0", "27", "1.13.1")) {
    expect_true(older_than_28(version), label = version)
  }
  for (version in c("28.0.4", "28.0.4-ce", "v29.0.0-rc.1", "100.0.0", "unknown", "", "vv27.0.0")) {
    expect_false(older_than_28(version), label = version)
  }
})

# ---------------------------------------------------------------------------
# sitrep_tauri_build_tools
# ---------------------------------------------------------------------------

test_that("sitrep_tauri_build_tools checks the Xcode Command Line Tools on macOS", {
  local_mocked_bindings(detect_current_platform = function() "mac",
                        xcode_clt_path = function() "/Library/Developer/CommandLineTools")
  res <- sitrep_tauri_build_tools(verbose = FALSE)
  expect_true(res$tools$xcode)
  expect_length(res$issues, 0)

  local_mocked_bindings(xcode_clt_path = function() NULL)
  res <- sitrep_tauri_build_tools(verbose = FALSE)
  expect_equal(res$issues, "Xcode Command Line Tools not found")
  expect_equal(res$recommendations, "Install Xcode Command Line Tools with: xcode-select --install")
})

test_that("sitrep_tauri_build_tools checks MSVC and reports WebView2 on Windows", {
  local_host("win", "x64")
  local_mocked_bindings(find_msvc = function(...) NULL,
                        webview2_version = function() "131.0.2903.112")
  res <- sitrep_tauri_build_tools(verbose = FALSE)
  expect_equal(res$issues, "MSVC Build Tools not found")
  expect_false(res$tools$msvc)
  expect_equal(res$tools$webview2, "131.0.2903.112")
})

test_that("sitrep_tauri_build_tools reports a missing clang", {
  local_host("win", "arm64")
  local_mocked_bindings(find_msvc = function(...) "C:\\BuildTools",
                        webview2_version = function() "131.0.2903.112",
                        find_arm64_clang = function(...) NULL)
  res <- sitrep_tauri_build_tools(verbose = FALSE)
  expect_equal(res$issues, "clang not found (needed to build for Windows on ARM64)")
  expect_false(res$tools$clang)
  expect_contains(res$recommendations, paste0(
    "Add Visual Studio's VC\\Tools\\Llvm\\x64\\bin (or ARM64\\bin) folder to PATH, ",
    "or install LLVM with its add-to-PATH option."
  ))
  msgs <- testthat::capture_messages(sitrep_tauri_build_tools())
  expect_true(any(grepl("clang: Not found", msgs, fixed = TRUE)))

  local_mocked_bindings(find_arm64_clang = function(...) "C:/LLVM/bin/clang.exe")
  res <- sitrep_tauri_build_tools(verbose = FALSE)
  expect_equal(res$issues, character(0))
  expect_true(res$tools$clang)
  expect_equal(res$tools$clang_path, "C:/LLVM/bin/clang.exe")

  # An x64 machine is not asked for clang.
  local_host("win", "x64")
  local_mocked_bindings(find_arm64_clang = function(...) NULL)
  res <- sitrep_tauri_build_tools(verbose = FALSE)
  expect_equal(res$issues, character(0))
  expect_null(res$tools$clang)
})

test_that("sitrep_tauri_build_tools gives one install line for the missing Linux packages", {
  local_mocked_bindings(
    detect_current_platform = function() "linux",
    check_linux_build_deps = function(...) list(
      family = "apt", missing = c("webkit", "rsvg"), optional_missing = "appindicator",
      hint = "sudo apt install libwebkit2gtk-4.1-dev librsvg2-dev",
      optional_hint = "sudo apt install libayatana-appindicator3-dev",
      requirements = c("webkit2gtk-4.1 >= 2.40", "librsvg-2.0")
    )
  )
  res <- sitrep_tauri_build_tools(verbose = FALSE)
  expect_equal(res$issues, "Linux build libraries missing")
  expect_equal(res$recommendations, c(
    "Install them with: sudo apt install libwebkit2gtk-4.1-dev librsvg2-dev",
    "Optional packages: sudo apt install libayatana-appindicator3-dev"
  ))
  expect_equal(res$tools$missing, c("webkit", "rsvg"))

  local_mocked_bindings(check_linux_build_deps = function(...) list(
    family = NA_character_, missing = "webkit", optional_missing = character(0),
    hint = NULL, optional_hint = NULL, requirements = "webkit2gtk-4.1 >= 2.40"
  ))
  expect_equal(sitrep_tauri_build_tools(verbose = FALSE)$recommendations,
               "Install the packages that provide: webkit2gtk-4.1 >= 2.40")
})

# ---------------------------------------------------------------------------
# sitrep_tauri_project
# ---------------------------------------------------------------------------

local_built_project <- function(env = parent.frame()) {
  local_fake_tauri_build(env = env)
  out <- file.path(withr::local_tempdir(.local_envir = env), "tauri-app")
  build_tauri_app(local_stub_app(env), out, app_name = "Demo App", runtime_strategy = "system", verbose = FALSE)
  out
}

test_that("sitrep_tauri_project returns its fields", {
  res <- sitrep_tauri_project(withr::local_tempdir(), verbose = FALSE)
  expect_true(all(c("project_dir", "is_tauri_project", "tauri_conf", "cargo_toml", "shinytauri_json", "app_files", "ui", "dist", "runtime", "container") %in% names(res)))
  expect_type(res$issues, "character")
  expect_type(res$recommendations, "character")
})

test_that("a missing folder is an issue", {
  res <- sitrep_tauri_project(file.path(withr::local_tempdir(), "nope"), verbose = FALSE)
  expect_equal(res$issues, "Project directory does not exist")
})

test_that("an empty folder is not a project", {
  res <- sitrep_tauri_project(withr::local_tempdir(), verbose = FALSE)
  expect_false(res$is_tauri_project)
  expect_true("Not a shinytauri project: no src-tauri/tauri.conf.json or resources/shinytauri.json" %in% res$issues)
})

test_that("sitrep_tauri_project finds each settings file", {
  tmp <- withr::local_tempdir()
  dir.create(file.path(tmp, "src-tauri"))
  writeLines('{"productName": "Demo App"}', file.path(tmp, "src-tauri", "tauri.conf.json"))
  not_project <- "Not a shinytauri project: no src-tauri/tauri.conf.json or resources/shinytauri.json"
  res <- sitrep_tauri_project(tmp, verbose = FALSE)
  expect_true(res$tauri_conf$exists)
  expect_false(res$shinytauri_json$exists)
  expect_false(res$is_tauri_project)
  expect_contains(res$issues, not_project)

  dir.create(file.path(tmp, "resources"))
  writeLines('{"backend": "native-r"}', file.path(tmp, "resources", "shinytauri.json"))
  res <- sitrep_tauri_project(tmp, verbose = FALSE)
  expect_true(res$shinytauri_json$exists)
  expect_true(res$is_tauri_project)
  expect_false(not_project %in% res$issues)
})

test_that("a built project has no issues", {
  out <- local_built_project()
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_true(res$is_tauri_project)
  expect_equal(res$issues, character(0))
  expect_equal(res$tauri_conf$product_name, "Demo App")
  expect_equal(res$shinytauri_json$backend, "native-r")
  expect_null(res$container)
  expect_true(any(grepl("\\.dmg$", res$dist$files)))
})

test_that("a built project reports its identity, Tauri version, app and pages", {
  out <- local_built_project()
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_equal(res$project_dir, fs::path_abs(out))
  expect_equal(res$tauri_conf$identifier, "com.shinytauri.demo-app")
  expect_equal(res$cargo_toml, list(exists = TRUE, tauri_version = SHINYTAURI_DEFAULTS$runtime_versions$tauri))
  expect_equal(res$app_files, list(exists = TRUE, type = "native"))
  expect_equal(res$ui$missing, character(0))
  expect_setequal(res$dist$files, c("Demo App.app", "Demo App_1.0.0_aarch64.dmg"))
})

test_that("a broken settings file is reported", {
  out <- local_built_project()
  writeLines("{", file.path(out, "resources", "shinytauri.json"))
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_true("resources/shinytauri.json is not valid JSON" %in% res$issues)
})

test_that("a broken tauri.conf.json is reported, with one recommendation", {
  out <- local_built_project()
  writeLines("{", file.path(out, "src-tauri", "tauri.conf.json"))
  writeLines("", file.path(out, "resources", "shinytauri.json"))
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_true(res$is_tauri_project)
  expect_equal(res$issues, c("src-tauri/tauri.conf.json is not valid JSON",
                             "resources/shinytauri.json is not valid JSON"))
  expect_equal(res$recommendations, "Create the project again with build_tauri_app() or export()")
  expect_false(res$tauri_conf$valid)
  expect_null(res$tauri_conf$product_name)
  expect_null(res$shinytauri_json$backend)
})

test_that("missing app files and pages are issues", {
  out <- local_built_project()
  unlink(file.path(out, "resources", "app"), recursive = TRUE)
  dir.create(file.path(out, "resources", "app"))
  unlink(file.path(out, "ui", c("lifecycle.html", "bridge.js", "usage.html")))
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_equal(res$issues, c("resources/app holds no app files",
                             "ui/lifecycle.html is missing",
                             "ui/bridge.js is missing",
                             "ui/usage.html is missing"))
  expect_equal(res$recommendations, "Create the project again with build_tauri_app() or export()")
  expect_equal(res$app_files, list(exists = FALSE, type = NULL))
  expect_equal(res$ui$missing, c("lifecycle.html", "bridge.js", "usage.html"))

  unlink(file.path(out, "resources", "app"), recursive = TRUE)
  expect_contains(sitrep_tauri_project(out, verbose = FALSE)$issues, "resources/app holds no app files")
})

test_that("a shinylive site is reported as such", {
  out <- local_built_project()
  writeLines("<html></html>", file.path(out, "resources", "app", "index.html"))
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_equal(res$app_files, list(exists = TRUE, type = "shinylive"))
})

test_that("an empty dist folder is reported but is not an issue", {
  out <- local_built_project()
  unlink(file.path(out, "dist"), recursive = TRUE)
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_equal(res$issues, character(0))
  expect_equal(res$dist$files, character(0))
  msgs <- testthat::capture_messages(sitrep_tauri_project(out))
  expect_true(any(grepl("dist: no bundles yet", msgs, fixed = TRUE)))
})

test_that("sitrep_tauri_project prints what it finds and changes nothing", {
  out <- local_built_project()
  files <- function() {
    info <- fs::dir_info(out, recurse = TRUE, all = TRUE)
    info[order(info$path), c("path", "type", "size", "modification_time")]
  }
  before <- files()
  msgs <- testthat::capture_messages(sitrep_tauri_project(out))
  expect_equal(files(), before)
  expect_true(any(grepl("Product name: Demo App", msgs, fixed = TRUE)))
  expect_true(any(grepl("This appears to be a shinytauri project", msgs, fixed = TRUE)))

  msgs <- testthat::capture_messages(sitrep_tauri_project(withr::local_tempdir()))
  expect_true(any(grepl("Create the project again with build_tauri_app() or export()", msgs, fixed = TRUE)))
})

# A project with every file check_tauri_project() looks for except the
# runtime, so each issue it reports is about the runtime or a link.
local_runtime_project <- function(backend = "native-r", strategy = "bundled",
                                  env = parent.frame()) {
  out <- withr::local_tempdir(.local_envir = env)
  dir.create(file.path(out, "src-tauri"))
  writeLines("{}", file.path(out, "src-tauri", "tauri.conf.json"))
  dir.create(file.path(out, "resources", "app"), recursive = TRUE)
  jsonlite::write_json(
    list(backend = backend, backend_config = list(runtime_strategy = strategy)),
    file.path(out, "resources", "shinytauri.json"), auto_unbox = TRUE
  )
  writeLines("app", file.path(out, "resources", "app", "app.R"))
  dir.create(file.path(out, "ui"))
  file.create(file.path(out, "ui", c("lifecycle.html", "bridge.js", "usage.html")))
  out
}

test_that("sitrep finds a bundled R runtime", {
  local_host("mac", "arm64")
  out <- local_runtime_project("native-r", "bundled")
  rt <- file.path(out, "resources", "runtime", "R")
  rscript <- file.path(rt, "portable-r-4.6.2", "bin", "Rscript")
  dir.create(dirname(rscript), recursive = TRUE)
  file.create(rscript)
  dir.create(file.path(rt, "library"))
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_equal(res$issues, character(0))
  expect_equal(res$runtime$strategy, "bundled")
  expect_same_path(res$runtime$executable, rscript)

  unlink(file.path(rt, "library"), recursive = TRUE)
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_equal(res$issues, "resources/runtime/R/library is missing")
  expect_equal(res$recommendations, "Create the project again with build_tauri_app() or export()")

  dir.create(file.path(rt, "library"))
  unlink(file.path(rt, "portable-r-4.6.2"), recursive = TRUE)
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_equal(res$issues, "resources/runtime/R holds no Rscript")
  expect_null(res$runtime$executable)

  # A system app has no runtime to check.
  out <- local_runtime_project("native-r", "system")
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_equal(res$issues, character(0))
  expect_equal(res$runtime$strategy, "system")
})

test_that("sitrep finds a bundled Python runtime", {
  local_host("mac", "arm64")
  out <- local_runtime_project("native-py", "bundled")
  rt <- file.path(out, "resources", "runtime", "Python")
  python <- file.path(rt, "python", "bin", "python3")
  dir.create(dirname(python), recursive = TRUE)
  file.create(python)
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_equal(res$issues, "resources/runtime/Python/lib/python/site-packages is missing")
  expect_same_path(res$runtime$executable, python)

  dir.create(file.path(rt, "lib", "python", "site-packages"), recursive = TRUE)
  expect_equal(sitrep_tauri_project(out, verbose = FALSE)$issues, character(0))

  # Windows looks for python.exe.
  local_host("win", "x64")
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_equal(res$issues, "resources/runtime/Python holds no Python interpreter")
  expect_null(res$runtime$executable)
  file.create(file.path(rt, "python", "python.exe"))
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_equal(res$issues, character(0))
  expect_same_path(res$runtime$executable, file.path(rt, "python", "python.exe"))
})

test_that("find_bundled_python looks where the wrapper looks, in its order", {
  local_host("mac", "arm64")
  rt <- withr::local_tempdir()
  expect_null(find_bundled_python(file.path(rt, "nope")))
  forms <- list(c("python", "bin", "python3"), c("python", "bin", "python"),
                c("python", "python3"), c("bin", "python3"), c("bin", "python"),
                "python3", c("install", "bin", "python3"))
  # `a` sorts before the `bin` folder of the flat layout.
  flat <- file.path(rt, "bin", "python3")
  dir.create(dirname(flat))
  file.create(flat)
  expect_same_path(find_bundled_python(rt), flat)
  for (form in rev(forms)) {
    path <- do.call(file.path, as.list(c(rt, "a", form)))
    dir.create(dirname(path), recursive = TRUE, showWarnings = FALSE)
    file.create(path)
    expect_same_path(find_bundled_python(rt), path)
  }
})

test_that("sitrep checks the runtime manifest", {
  out <- local_runtime_project("native-r", "auto-download")
  path <- file.path(out, "resources", "app", "runtime-manifest.json")
  label <- "resources/app/runtime-manifest.json"
  good <- list(
    schema_version = "2", language = "r", version = "4.6.2",
    download_url = "https://github.com/portable-r/portable-r/releases/download/v4.6.2/portable-r-4.6.2-macos-arm64.tar.gz",
    install_path = "~/.shinytauri/runtimes/R-4.6.2", platform = "mac", arch = "arm64",
    sha256 = strrep("a", 64)
  )
  write <- function(manifest) jsonlite::write_json(manifest, path, auto_unbox = TRUE)
  check <- function() sitrep_tauri_project(out, verbose = FALSE)

  expect_equal(check()$issues, paste(label, "is missing"))
  writeLines("{", path)
  expect_equal(check()$issues, paste(label, "is not valid JSON"))

  write(good)
  res <- check()
  expect_equal(res$issues, character(0))
  expect_equal(res$runtime$manifest$download_url, good$download_url)

  bad <- list(
    list(modifyList(good, list(schema_version = "1")), 'schema_version is not "2"'),
    list(modifyList(good, list(language = "python")), 'language is not "r"'),
    list(modifyList(good, list(download_url = "http://example.com/r.tar.gz")),
         "download_url is not an https URL"),
    list(good[names(good) != "install_path"], "install_path is missing")
  )
  for (case in bad) {
    write(case[[1]])
    expect_equal(check()$issues, paste0(label, ": ", case[[2]]))
  }

  no_sha <- paste0("The runtime manifest has no sha256; ",
                   "the download will not be verified.")
  msgs <- testthat::capture_messages(sitrep_tauri_project(out))
  expect_false(any(grepl(no_sha, msgs, fixed = TRUE)))
  write(good[names(good) != "sha256"])
  expect_equal(check()$issues, character(0))
  msgs <- testthat::capture_messages(sitrep_tauri_project(out))
  expect_true(any(grepl(no_sha, msgs, fixed = TRUE)))

  # A Python app's manifest names Python.
  out <- local_runtime_project("native-py", "auto-download")
  path <- file.path(out, "resources", "app", "runtime-manifest.json")
  write(modifyList(good, list(language = "python")))
  expect_equal(check()$issues, character(0))
  write(good)
  expect_equal(check()$issues, paste0(label, ': language is not "python"'))
})

test_that("sitrep reports dead links and links to folders", {
  skip_on_os("windows")
  out <- local_runtime_project("native-r", "system")
  target <- withr::local_tempdir()
  writeLines("x", file.path(target, "file"))
  app <- file.path(out, "resources", "app")
  file.symlink(file.path(target, "file"), file.path(app, "file-link"))
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_equal(res$issues, character(0))
  expect_equal(res$runtime$links, character(0))

  file.symlink(target, file.path(app, "folder-link"))
  file.symlink(file.path(target, "missing"), file.path(out, "resources", "dead-link"))
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_setequal(res$issues, c("resources/dead-link is a link to nothing",
                                "resources/app/folder-link is a link to a folder"))
  expect_setequal(res$runtime$links, c("resources/dead-link", "resources/app/folder-link"))
})

# A built project, which has no issues, whose shinytauri.json names the
# container backend with `backend_config`. With `dockerfiles`, it also holds
# the Dockerfile and entrypoint a container build writes.
local_container_project <- function(backend_config, dockerfiles, env = parent.frame()) {
  out <- local_built_project(env)
  path <- file.path(out, "resources", "shinytauri.json")
  settings <- jsonlite::read_json(path)
  settings$backend <- "container"
  settings$backend_config <- backend_config
  jsonlite::write_json(settings, path, auto_unbox = TRUE)
  if (dockerfiles) {
    dir <- file.path(out, "resources", "dockerfiles")
    dir.create(dir)
    writeLines("FROM x", file.path(dir, "Dockerfile"))
    writeLines("#!/bin/bash", file.path(dir, "entrypoint.sh"))
  }
  out
}

test_that("sitrep checks a container project's Dockerfile", {
  out <- local_container_project(list(app_slug = "my-app", container_engine = "docker"),
                                 dockerfiles = FALSE)
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_equal(res$issues, c("resources/dockerfiles/Dockerfile is missing",
                             "resources/dockerfiles/entrypoint.sh is missing"))
  expect_equal(res$recommendations, "Create the project again with build_tauri_app() or export()")
  expect_equal(res$container, list(image = "shinytauri/my-app:latest", label = NULL, engine = "docker"))
})

test_that("sitrep names the image and its label", {
  out <- local_container_project(list(app_slug = "my-app", container_engine = "docker"),
                                 dockerfiles = TRUE)
  label <- substr(unname(tools::sha256sum(file.path(out, "resources", "dockerfiles", "Dockerfile"))), 1, 12)
  expect_match(label, "^[0-9a-f]{12}$")

  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_equal(res$issues, character(0))
  expect_equal(res$container, list(image = "shinytauri/my-app:latest", label = label, engine = "docker"))
  msgs <- testthat::capture_messages(sitrep_tauri_project(out))
  expect_true(any(grepl(paste0("Container image: shinytauri/my-app:latest (label ", label, ")"),
                        msgs, fixed = TRUE)))

  # A tag names the image's tag; with no slug, the wrapper uses the app
  # type's image.
  out <- local_container_project(list(app_slug = "my-app", container_engine = "podman",
                                      container_tag = "4.6.2"), dockerfiles = TRUE)
  expect_equal(sitrep_tauri_project(out, verbose = FALSE)$container$image, "shinytauri/my-app:4.6.2")
  out <- local_container_project(list(app_type = "py-shiny", container_engine = "docker"),
                                 dockerfiles = TRUE)
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_equal(res$issues, character(0))
  expect_equal(res$container$image, "shinytauri/py-shiny:latest")
})

test_that("sitrep reports bad container settings", {
  out <- local_container_project(list(app_slug = "my-app", container_engine = "lxc",
                                      container_volumes = list("/etc" = "/data"),
                                      container_env = list(PORT = "1")),
                                 dockerfiles = TRUE)
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_length(res$issues, 3)
  expect_equal(res$issues[[1]], "backend_config.container_engine must be docker or podman, not lxc")
  expect_match(res$issues[[2]], "PORT", fixed = TRUE)
  expect_match(res$issues[[3]], "/etc", fixed = TRUE)
  expect_equal(res$container$engine, "lxc")

  # The issues are plain text when the console has colours and links.
  withr::local_options(cli.num_colors = 256L, cli.hyperlink = TRUE)
  issues <- sitrep_tauri_project(out, verbose = FALSE)$issues
  expect_equal(issues[[3]], "Refusing to mount /etc into the container: it is a system folder.")
  expect_false(any(grepl("\033", issues, fixed = TRUE)))
})

test_that("a configured image needs no Dockerfile", {
  out <- local_container_project(list(app_slug = "my-app", container_engine = "docker",
                                      container_image = "rocker/shiny:4.6.2"),
                                 dockerfiles = FALSE)
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_equal(res$issues, character(0))
  expect_equal(res$container, list(image = "rocker/shiny:4.6.2", label = NULL, engine = "docker"))
})

test_that("project_container_image names the image as the wrapper does", {
  name <- function(...) project_container_image(list(...))
  expect_equal(name(container_image = "rocker/shiny", container_tag = "4.6.2"), "rocker/shiny:4.6.2")
  expect_equal(name(container_image = "localhost:5000/app"), "localhost:5000/app:latest")
  expect_equal(name(container_image = "localhost:5000/app:v1", container_tag = "x"), "localhost:5000/app:v1")
  digest <- paste0("ghcr.io/owner/app@sha256:", strrep("a", 64))
  expect_equal(name(container_image = digest, container_tag = "x"), digest)
  expect_equal(name(container_image = "", app_slug = "my-app", container_tag = ""), "shinytauri/my-app:latest")
  expect_equal(name(app_slug = ""), "shinytauri/r-shiny:latest")
  expect_equal(name(app_type = "r-shiny"), "shinytauri/r-shiny:latest")
  expect_equal(name(app_type = "py-shiny", container_tag = "3.12"), "shinytauri/py-shiny:3.12")
  expect_equal(name(app_type = "r-py-shiny"), "shinytauri/r-py-shiny:latest")
  expect_equal(project_container_image(NULL), "shinytauri/r-shiny:latest")
})

# A suite built with the fake Tauri build: `live`, a shinylive app whose
# conversion is faked, and `dash`, an R app with the suite's `strategy` and
# the further settings in `dash`. An `icon` in `dash` is written at the suite
# root. `container` is the suite's container section. Returns the project
# folder.
local_built_suite <- function(strategy = "system", dash = list(),
                              container = NULL, env = parent.frame()) {
  local_fake_tauri_build(env = env)
  local_no_r_lookup(env = env)
  local_no_repo_check(env = env)
  testthat::local_mocked_bindings(
    convert_shiny_to_shinylive = function(appdir, output_dir, subdir = NULL,
                                          overwrite = FALSE, verbose = TRUE) {
      fs::dir_create(fs::path(output_dir, "shinylive"), recurse = TRUE)
      writeLines("asset", fs::path(output_dir, "shinylive", "webr.js"))
      fs::dir_create(fs::path(output_dir, subdir), recurse = TRUE)
      writeLines("<html></html>", fs::path(output_dir, subdir, "index.html"))
      fs::path_abs(output_dir)
    },
    # Staging writes dependencies.json, which would query Posit Package Manager.
    query_sysreqs = function(...) character(0),
    .env = env
  )
  root <- withr::local_tempdir(.local_envir = env)
  for (id in c("live", "dash")) {
    fs::dir_create(fs::path(root, "apps", id))
    writeLines("library(shiny)\nshinyApp(fluidPage(), function(input, output) {})",
               fs::path(root, "apps", id, "app.R"))
  }
  if (!is.null(dash$icon)) {
    writeBin(as.raw(1:16), fs::path(root, dash$icon))
  }
  config <- list(
    app = list(name = "Suite", version = "1.0.0"),
    build = list(type = "r-shiny", runtime_strategy = strategy),
    apps = list(
      list(id = "live", name = "Live", path = "./apps/live",
           runtime_strategy = "shinylive"),
      utils::modifyList(list(id = "dash", name = "Dash", path = "./apps/dash"), dash)
    )
  )
  config$container <- container
  destdir <- file.path(withr::local_tempdir(.local_envir = env), "out")
  export_multi_app(root, destdir, config, verbose = FALSE)$tauri_app
}

test_that("a built suite has no issues", {
  skip_if_not_installed("renv")
  out <- local_built_suite()
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_true(res$is_tauri_project)
  expect_identical(res$issues, character(0))
  expect_equal(res$app_files, list(exists = TRUE, type = "suite"))
  expect_equal(res$suite$apps, c("live", "dash"))
  expect_equal(res$ui$missing, character(0))
  expect_null(res$container)
})

test_that("sitrep names each missing suite part", {
  skip_if_not_installed("renv")
  out <- local_built_suite(dash = list(icon = "dash.png"))
  expect_identical(sitrep_tauri_project(out, verbose = FALSE)$issues, character(0))
  cases <- list(
    c("resources/apps/dash", 'resources/apps/dash holds no app files (app "dash")'),
    c("resources/shinylive-site/live/index.html",
      'resources/shinylive-site/live/index.html is missing (app "live")'),
    c("resources/shinylive-site/shinylive", "resources/shinylive-site/shinylive is missing"),
    c("ui/launcher.html", "ui/launcher.html is missing"),
    c("ui/assets/apps/dash.png", 'ui/assets/apps/dash.png is missing (app "dash")')
  )
  for (case in cases) {
    copy <- file.path(withr::local_tempdir(), "tauri-app")
    fs::dir_copy(out, copy)
    unlink(file.path(copy, case[[1]]), recursive = TRUE)
    res <- sitrep_tauri_project(copy, verbose = FALSE)
    expect_identical(res$issues, case[[2]], label = case[[1]])
    # A suite's missing files are issues, not app_files.
    expect_equal(res$app_files, list(exists = TRUE, type = "suite"), label = case[[1]])
    expect_equal(res$recommendations, "Create the project again with build_tauri_app() or export()")
  }
})

test_that("sitrep reports a manifest the wrapper refuses", {
  skip_if_not_installed("renv")
  out <- local_built_suite()
  writeLines('{"apps": []}', file.path(out, "resources", "apps-manifest.json"))
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_identical(res$issues,
                   "resources/apps-manifest.json: apps must be a list of one or more apps")
  expect_equal(res$app_files, list(exists = TRUE, type = "suite"))
  expect_equal(res$suite$apps, character(0))
})

test_that("sitrep checks each auto-download app's runtime manifest", {
  skip_if_not_installed("renv")
  # The runtime manifest would fetch the published checksum.
  local_mocked_bindings(fetch_published_sha256 = function(...) strrep("a", 64))
  out <- local_built_suite(strategy = "auto-download")
  path <- file.path(out, "resources", "apps", "dash", "runtime-manifest.json")
  expect_true(file.exists(path))
  expect_identical(sitrep_tauri_project(out, verbose = FALSE)$issues, character(0))

  unlink(path)
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_identical(res$issues, "resources/apps/dash/runtime-manifest.json is missing")
})

test_that("sitrep checks a suite's bundled runtime per language", {
  skip_if_not_installed("renv")
  local_mocked_bindings(
    embed_r_runtime = function(output_dir, ...) invisible(fs::path(output_dir, "runtime", "R")),
    check_runtime_links = function(...) invisible(TRUE)
  )
  out <- local_built_suite(strategy = "bundled")
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_true(any(startsWith(res$issues, "resources/runtime/R holds no Rscript")))
  expect_identical(res$issues, c("resources/runtime/R holds no Rscript",
                                 "resources/runtime/R/library is missing"))

  rt <- file.path(out, "resources", "runtime", "R")
  rscript <- file.path(rt, "portable-r-4.6.2", "bin", "Rscript")
  dir.create(dirname(rscript), recursive = TRUE)
  file.create(rscript)
  dir.create(file.path(rt, "library"))
  expect_identical(sitrep_tauri_project(out, verbose = FALSE)$issues, character(0))
})

test_that("sitrep checks a suite's container settings", {
  skip_if_not_installed("renv")
  local_mocked_bindings(validate_container_available = function(...) "docker")
  out <- local_built_suite(dash = list(runtime_strategy = "container"),
                           container = list(image = "rocker/shiny"))
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_identical(res$issues, character(0))
  expect_equal(res$container$image, "rocker/shiny:latest")
})

test_that("a suite never gets the single app's files issue", {
  skip_if_not_installed("renv")
  out <- local_built_suite()
  expect_false(dir.exists(file.path(out, "resources", "app")))
  res <- sitrep_tauri_project(out, verbose = FALSE)
  expect_false("resources/app holds no app files" %in% res$issues)
})

# ---------------------------------------------------------------------------
# sitrep_shinytauri (aggregator)
# ---------------------------------------------------------------------------

test_that("sitrep_shinytauri returns list with system/dependencies/build_tools/project keys", {
  minimal <- list(issues = character(0), recommendations = character(0))
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_system",
                function(...) minimal)
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_dependencies",
                function(...) minimal)
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_build_tools",
                function(...) minimal)
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_project",
                function(...) minimal)

  result <- sitrep_shinytauri(verbose = FALSE)

  expect_type(result, "list")
  expect_true(all(c("system", "dependencies", "build_tools", "project") %in% names(result)))
})

test_that("sitrep_shinytauri returns invisibly", {
  minimal <- list(issues = character(0), recommendations = character(0))
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_system",
                function(...) minimal)
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_dependencies",
                function(...) minimal)
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_build_tools",
                function(...) minimal)
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_project",
                function(...) minimal)

  # withVisible detects invisible
  vis <- withVisible(sitrep_shinytauri(verbose = FALSE))
  expect_false(vis$visible)
})

test_that("sitrep_shinytauri with no issues says the build should work", {
  minimal <- list(issues = character(0), recommendations = character(0))
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_system",
                function(...) minimal)
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_dependencies",
                function(...) minimal)
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_build_tools",
                function(...) minimal)
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_project",
                function(...) minimal)

  msgs <- testthat::capture_messages(sitrep_shinytauri(verbose = TRUE))

  expect_true(any(grepl("All systems ready! You should be able to build Tauri apps successfully",
                        msgs, fixed = TRUE)))
})

test_that("a project missing one settings file is an issue, and the summary is not ready", {
  minimal <- list(issues = character(0), recommendations = character(0))
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_system",
                function(...) minimal)
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_dependencies",
                function(...) minimal)
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_build_tools",
                function(...) minimal)

  out <- local_built_project()
  for (file in c("src-tauri/tauri.conf.json", "resources/shinytauri.json")) {
    path <- file.path(out, file)
    kept <- readLines(path)
    unlink(path)

    res <- sitrep_tauri_project(out, verbose = FALSE)
    expect_false(res$is_tauri_project)
    expect_equal(res$issues, "Not a shinytauri project: no src-tauri/tauri.conf.json or resources/shinytauri.json")
    expect_equal(res$recommendations, "Create the project again with build_tauri_app() or export()")
    expect_error(run_tauri_app(out, verbose = FALSE), class = "shinytauri_not_tauri_project")

    msgs <- testthat::capture_messages(sitrep_shinytauri(out, verbose = TRUE))
    expect_false(any(grepl("All systems ready", msgs, fixed = TRUE)))
    expect_true(any(grepl("Found 1 total issue", msgs, fixed = TRUE)))
    expect_true(any(grepl("Create the project again with build_tauri_app() or export()", msgs, fixed = TRUE)))

    writeLines(kept, path)
  }
  expect_true(sitrep_tauri_project(out, verbose = FALSE)$is_tauri_project)
})

test_that("sitrep_shinytauri passes project_dir to sitrep_tauri_project", {
  minimal <- list(issues = character(0), recommendations = character(0))
  project_rec <- mockery::mock(minimal)

  mockery::stub(sitrep_shinytauri, "sitrep_tauri_system",
                function(...) minimal)
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_dependencies",
                function(...) minimal)
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_build_tools",
                function(...) minimal)
  mockery::stub(sitrep_shinytauri, "sitrep_tauri_project",
                function(project_dir, ...) {
                  project_rec(project_dir = project_dir)
                })

  sitrep_shinytauri(project_dir = "/my/test/dir", verbose = FALSE)
  expect_equal(mockery::mock_args(project_rec)[[1]]$project_dir, "/my/test/dir")
})

test_that("sitrep_shinytauri leaves the project out where there is none", {
  minimal <- list(issues = character(0), recommendations = character(0))
  for (part in c("sitrep_tauri_system", "sitrep_tauri_dependencies", "sitrep_tauri_build_tools")) {
    mockery::stub(sitrep_shinytauri, part, function(...) minimal)
  }
  withr::local_dir(withr::local_tempdir())
  msgs <- testthat::capture_messages(res <- sitrep_shinytauri())
  expect_length(res$project$issues, 0)
  expect_false(res$project$is_tauri_project)
  expect_true(any(grepl("No exported project here", msgs, fixed = TRUE)))
  expect_true(any(grepl("All systems ready", msgs, fixed = TRUE)))

  # A folder that was named must hold a project.
  expect_length(sitrep_shinytauri(".", verbose = FALSE)$project$issues, 1)
  # The current directory is checked when it holds one, even a broken one.
  dir.create("src-tauri")
  writeLines("{}", "src-tauri/tauri.conf.json")
  expect_gt(length(sitrep_shinytauri(verbose = FALSE)$project$issues), 0)
})

test_that("sitrep_tauri_system lists the runtimes in the cache, not folders inside them", {
  local_sitrep_system()
  root <- local_cache_root()
  dir.create(file.path(root, "python/mac/arm64/3.14.10/python/lib/itcl4.3.8"), recursive = TRUE)
  dir.create(file.path(root, "r/win/x64/4.6.2/lib/4.6.2"), recursive = TRUE)
  res <- sitrep_tauri_system(verbose = FALSE)
  expect_equal(res$cached_python_versions, "3.14.10")
  expect_equal(res$cached_r_versions, "4.6.2")
})
