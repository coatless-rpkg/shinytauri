# Integration tests for shinytauri
# These test the full export pipeline across app types and strategies
# Availability helpers live in helper-shinylive.R
shinylive_available <- r_shinylive_available

# --- App Check ---

test_that("e2e: app_check passes for valid R app", {
  local_no_tauri_lookup()
  local_tauri_toolchain_ok()
  skip_if_not(shinylive_available(), "shinylive not available")
  d <- tempfile(); dir.create(d)
  on.exit(unlink(d, TRUE), add = TRUE)
  writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})", file.path(d, "app.R"))
  r <- app_check(d, verbose = FALSE)
  expect_true(r$pass)
  expect_length(r$errors, 0)
})

test_that("e2e: app_check fails for invalid app", {
  local_no_tauri_lookup()
  local_tauri_toolchain_ok()
  d <- tempfile(); dir.create(d)
  on.exit(unlink(d, TRUE), add = TRUE)
  r <- app_check(d, verbose = FALSE)
  expect_false(r$pass)
})

# --- shinylive strategy (new API) ---

test_that("e2e: r-shiny + shinylive strategy produces shinylive output", {
  local_no_tauri_lookup()
  skip_if_not(shinylive_available(), "shinylive not available")
  d <- tempfile(); dir.create(d); o <- tempfile()
  on.exit(unlink(c(d, o), TRUE), add = TRUE)
  writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})", file.path(d, "app.R"))
  r <- export(d, o, app_type = "r-shiny", runtime_strategy = "shinylive",
              sign = FALSE, build = FALSE, overwrite = TRUE, verbose = FALSE)
  expect_true(fs::dir_exists(r$converted_app))
  expect_true(fs::file_exists(fs::path(r$converted_app, "index.html")))
})

test_that("e2e: autodetect from app.R defaults to r-shiny + shinylive", {
  local_no_tauri_lookup()
  skip_if_not(shinylive_available(), "shinylive not available")
  d <- tempfile(); dir.create(d); o <- tempfile()
  on.exit(unlink(c(d, o), TRUE), add = TRUE)
  writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})", file.path(d, "app.R"))
  r <- export(d, o, sign = FALSE, build = FALSE, overwrite = TRUE, verbose = FALSE)
  expect_true(fs::dir_exists(r$converted_app))
  expect_true(fs::file_exists(fs::path(r$converted_app, "index.html")))
})

# --- shinylive strategy (legacy app_type) ---

test_that("e2e: legacy r-shinylive export still works with deprecation warning", {
  local_no_tauri_lookup()
  skip_if_not(shinylive_available(), "shinylive not available")
  d <- tempfile(); dir.create(d); o <- tempfile()
  on.exit(unlink(c(d, o), TRUE), add = TRUE)
  writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})", file.path(d, "app.R"))

  # The warning is expected; the build must still finish.
  expect_warning(
    export(d, o, app_type = "r-shinylive", sign = FALSE, build = FALSE,
           overwrite = TRUE, verbose = FALSE),
    class = "shinytauri_deprecated_app_type"
  )

  # Re-run suppressed to capture the result.
  o2 <- tempfile(); on.exit(unlink(o2, TRUE), add = TRUE)
  r <- suppressWarnings(
    export(d, o2, app_type = "r-shinylive", sign = FALSE, build = FALSE,
           overwrite = TRUE, verbose = FALSE)
  )
  expect_true(fs::dir_exists(r$converted_app))
  expect_true(fs::file_exists(fs::path(r$converted_app, "index.html")))
})

# --- r-shiny ---

test_that("e2e: r-shiny system export copies app and writes dependencies", {
  local_no_tauri_lookup()
  skip_if_not_installed("renv")
  local_no_repo_check()
  local_no_sysreqs_lookup()
  d <- tempfile(); dir.create(d); o <- tempfile()
  on.exit(unlink(c(d, o), TRUE), add = TRUE)
  writeLines(c("library(shiny)", "library(ggplot2)"), file.path(d, "app.R"))
  r <- export(d, o, app_type = "r-shiny", runtime_strategy = "system",
              sign = FALSE, build = FALSE, overwrite = TRUE, verbose = FALSE)
  expect_true(fs::file_exists(fs::path(o, "shiny-app", "app.R")))
  expect_true(fs::file_exists(fs::path(o, "shiny-app", "dependencies.json")))
  deps <- jsonlite::fromJSON(fs::path(o, "shiny-app", "dependencies.json"))
  expect_equal(deps$language, "r")
  expect_true("shiny" %in% deps$packages)
  expect_true("ggplot2" %in% deps$packages)
})

test_that("e2e: r-shiny auto-download writes runtime manifest", {
  local_no_tauri_lookup()
  local_no_repo_check()
  local_no_sysreqs_lookup()
  # auto-download is unavailable on Linux (no portable-r builds).
  skip_on_os("linux")
  skip_if_not_installed("renv")
  d <- tempfile(); dir.create(d); o <- tempfile()
  on.exit(unlink(c(d, o), TRUE), add = TRUE)
  writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})", file.path(d, "app.R"))
  local_mocked_bindings(fetch_published_sha256 = function(...) NULL)
  # Pin R version via config so the test doesn't depend on r_latest_version()
  yaml::write_yaml(list(dependencies = list(r = list(version = "4.4.1"))),
                   file.path(d, "_shinytauri.yml"))
  r <- export(d, o, app_type = "r-shiny", runtime_strategy = "auto-download",
              sign = FALSE, build = FALSE, overwrite = TRUE, verbose = FALSE)
  manifest_path <- fs::path(o, "shiny-app", "runtime-manifest.json")
  expect_true(fs::file_exists(manifest_path))
  m <- jsonlite::fromJSON(manifest_path)
  expect_equal(m$language, "r")
  expect_equal(m$version, "4.4.1")
})

test_that("e2e: r-shiny container export warns but succeeds", {
  local_no_tauri_lookup()
  local_no_r_lookup()
  skip_if_not_installed("renv")
  local_no_repo_check()
  local_no_sysreqs_lookup()
  d <- tempfile(); dir.create(d); o <- tempfile()
  on.exit(unlink(c(d, o), TRUE), add = TRUE)
  writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})", file.path(d, "app.R"))
  call_export <- function() {
    export(d, o, app_type = "r-shiny", runtime_strategy = "container",
           sign = FALSE, build = FALSE, overwrite = TRUE, verbose = FALSE)
  }
  # No R test runs a real engine: here the build machine has none.
  local_mocked_bindings(validate_container_available = function(...) cli::cli_abort("none"))
  r <- NULL
  expect_warning(r <- call_export(), "Container engine not available",
                 class = "shinytauri_container_engine_unavailable")
  expect_true(!is.null(r$converted_app))
})

# --- py-shiny ---

test_that("e2e: py-shiny container export warns but succeeds", {
  local_no_tauri_lookup()
  d <- tempfile(); dir.create(d); o <- tempfile()
  on.exit(unlink(c(d, o), TRUE), add = TRUE)
  writeLines("from shiny import App, ui\napp=App(ui.page_fluid(),None)", file.path(d, "app.py"))
  writeLines("shiny", file.path(d, "requirements.txt"))
  call_export <- function() {
    export(d, o, app_type = "py-shiny", runtime_strategy = "container",
           sign = FALSE, build = FALSE, overwrite = TRUE, verbose = FALSE)
  }
  # No R test runs a real engine: here the build machine has none.
  local_mocked_bindings(validate_container_available = function(...) cli::cli_abort("none"))
  r <- NULL
  expect_warning(r <- call_export(), "Container engine not available",
                 class = "shinytauri_container_engine_unavailable")
  expect_true(!is.null(r$converted_app))
})

test_that("e2e: py-shiny auto-download writes Python runtime manifest", {
  local_no_tauri_lookup()
  d <- tempfile(); dir.create(d); o <- tempfile()
  on.exit(unlink(c(d, o), TRUE), add = TRUE)
  writeLines("from shiny import App, ui\napp=App(ui.page_fluid(),None)", file.path(d, "app.py"))
  writeLines("shiny", file.path(d, "requirements.txt"))
  # Avoid network access: return pin release for any version
  local_mocked_bindings(
    python_resolve_pbs = function(v) list(version = v, release = "20250101"),
    fetch_published_sha256 = function(...) NULL,
    .package = "shinytauri"
  )
  r <- export(d, o, app_type = "py-shiny", runtime_strategy = "auto-download",
              sign = FALSE, build = FALSE, overwrite = TRUE, verbose = FALSE)
  manifest_path <- fs::path(o, "shiny-app", "runtime-manifest.json")
  expect_true(fs::file_exists(manifest_path))
  m <- jsonlite::fromJSON(manifest_path)
  expect_equal(m$language, "python")
})

test_that("e2e: py-shiny system export copies app and writes dependencies", {
  local_no_tauri_lookup()
  local_python_ok()
  d <- tempfile(); dir.create(d); o <- tempfile()
  on.exit(unlink(c(d, o), TRUE), add = TRUE)
  writeLines("from shiny import App, ui\napp=App(ui.page_fluid(),None)", file.path(d, "app.py"))
  writeLines("shiny", file.path(d, "requirements.txt"))
  r <- export(d, o, app_type = "py-shiny", runtime_strategy = "system",
              sign = FALSE, build = FALSE, overwrite = TRUE, verbose = FALSE)
  expect_true(fs::file_exists(fs::path(o, "shiny-app", "app.py")))
  deps <- jsonlite::fromJSON(fs::path(o, "shiny-app", "dependencies.json"))
  expect_equal(deps$language, "python")
  expect_true("shiny" %in% deps$packages)
})

# --- Python shinylive ---

test_that("e2e: py-shiny + shinylive strategy produces shinylive output", {
  local_no_tauri_lookup()
  skip_if_not(py_shinylive_available(), "Python shinylive CLI not available")
  d <- tempfile(); dir.create(d); o <- tempfile()
  on.exit(unlink(c(d, o), TRUE), add = TRUE)
  writeLines("from shiny import App, ui\napp=App(ui.page_fluid(),None)", file.path(d, "app.py"))
  r <- export(d, o, app_type = "py-shiny", runtime_strategy = "shinylive",
              sign = FALSE, build = FALSE, overwrite = TRUE, verbose = FALSE)
  expect_true(fs::dir_exists(r$converted_app))
  expect_true(fs::file_exists(fs::path(r$converted_app, "index.html")))
})

test_that("e2e: autodetect from app.py defaults to py-shiny + shinylive", {
  local_no_tauri_lookup()
  skip_if_not(py_shinylive_available(), "Python shinylive CLI not available")
  d <- tempfile(); dir.create(d); o <- tempfile()
  on.exit(unlink(c(d, o), TRUE), add = TRUE)
  writeLines("from shiny import App, ui\napp=App(ui.page_fluid(),None)", file.path(d, "app.py"))
  r <- export(d, o, sign = FALSE, build = FALSE, overwrite = TRUE, verbose = FALSE)
  expect_true(fs::dir_exists(r$converted_app))
  expect_true(fs::file_exists(fs::path(r$converted_app, "index.html")))
})

# --- Template Assembly ---

test_that("e2e: process_templates writes the shell page and shinytauri.json for system and shinylive", {
  for (strategy in c("system", "shinylive")) {
    d <- withr::local_tempdir()
    dir.create(file.path(d, "resources", "assets"), recursive = TRUE)
    process_templates(d, "Test App", "r-shiny", runtime_strategy = strategy,
                      config = list(app = list(version = "1.0.0")), verbose = FALSE)
    settings <- jsonlite::read_json(file.path(d, "resources", "shinytauri.json"))
    expect_equal(settings$backend, if (strategy == "system") "native-r" else "shinylive")
    expect_equal(settings$backend_config$runtime_strategy, strategy)
    expect_true(file.exists(file.path(d, "ui", "lifecycle.html")))
    expect_true(file.exists(file.path(d, "ui", "bridge.js")))
    expect_false(file.exists(file.path(d, "package.json")))
    expect_false(file.exists(file.path(d, "main.js")))
  }
})

test_that("e2e: process_templates assembles container with Dockerfile", {
  local_no_r_lookup()
  local_mocked_bindings(query_sysreqs = function(...) character(0))
  d <- tempfile(); dir.create(d)
  dir.create(file.path(d, "resources", "assets"), recursive = TRUE)
  on.exit(unlink(d, TRUE), add = TRUE)
  # The app's package manifest, in resources/app, where copy_app_files()
  # puts the app.
  dir.create(file.path(d, "resources", "app"))
  writeLines('{"language": "r", "packages": ["shiny", "ggplot2"]}',
             file.path(d, "resources", "app", "dependencies.json"))
  process_templates(d, "Container App", "r-shiny", runtime_strategy = "container",
                    config = list(app = list(version = "1.0.0")), verbose = FALSE)
  expect_true(file.exists(file.path(d, "resources", "dockerfiles", "Dockerfile")))
  expect_true(file.exists(file.path(d, "resources", "dockerfiles", "entrypoint.sh")))
  expect_false(file.exists(file.path(d, "dockerfiles")))
  dockerfile <- readLines(file.path(d, "resources", "dockerfiles", "Dockerfile"))
  expect_true(any(grepl("ggplot2", dockerfile)))
  settings <- jsonlite::read_json(file.path(d, "resources", "shinytauri.json"))
  expect_equal(settings$backend, "container")
})

test_that("e2e: process_templates assembles py-shiny container with Python Dockerfile", {
  d <- tempfile(); dir.create(d)
  dir.create(file.path(d, "resources", "assets"), recursive = TRUE)
  on.exit(unlink(d, TRUE), add = TRUE)
  process_templates(d, "Py Container", "py-shiny", runtime_strategy = "container",
                    config = list(app = list(version = "1.0.0")), verbose = FALSE)
  expect_true(file.exists(file.path(d, "resources", "dockerfiles", "Dockerfile")))
  expect_true(file.exists(file.path(d, "resources", "dockerfiles", "entrypoint.sh")))
  # Verify it's the Python Dockerfile, not the R one
  dockerfile <- readLines(file.path(d, "resources", "dockerfiles", "Dockerfile"))
  expect_true(any(grepl("python", dockerfile, ignore.case = TRUE)))
})

test_that("e2e: r-shiny container Dockerfile is R-based", {
  local_no_r_lookup()
  d <- tempfile(); dir.create(d)
  dir.create(file.path(d, "resources", "assets"), recursive = TRUE)
  on.exit(unlink(d, TRUE), add = TRUE)
  process_templates(d, "R Container", "r-shiny", runtime_strategy = "container",
                    config = list(app = list(version = "1.0.0")), verbose = FALSE)
  dockerfile <- readLines(file.path(d, "resources", "dockerfiles", "Dockerfile"))
  expect_true(any(grepl("rocker|r-base", dockerfile, ignore.case = TRUE)))
})

test_that("e2e: process_templates copies the installer license into the build", {
  d <- tempfile(); dir.create(d)
  dir.create(file.path(d, "resources", "assets"), recursive = TRUE)
  on.exit(unlink(d, TRUE), add = TRUE)
  license <- withr::local_tempfile(fileext = ".txt")
  writeLines("Terms of use", license)
  cfg <- list(app = list(version = "1.0.0"),
              installer = list(license_file = license))
  process_templates(d, "Licensed App", "r-shiny", runtime_strategy = "system",
                    config = cfg, platform = "win", verbose = FALSE)
  expect_equal(readLines(file.path(d, installer_license_path(license, "nsis"))), "Terms of use")
})

# --- Config Round-Trip ---

test_that("e2e: init_config creates valid config that reads back", {
  d <- tempfile(); dir.create(d)
  on.exit(unlink(d, TRUE), add = TRUE)
  writeLines("library(shiny)", file.path(d, "app.R"))
  init_config(d, app_name = "Round Trip", verbose = FALSE)
  expect_true(file.exists(file.path(d, "_shinytauri.yml")))
  cfg <- read_config(d)
  expect_equal(cfg$app$name, "Round Trip")
})

# --- Brand.yml ---

test_that("e2e: brand.yml is read and applied", {
  d <- tempfile(); dir.create(d)
  on.exit(unlink(d, TRUE), add = TRUE)
  writeLines(c("meta:", "  name: Branded App", "color:", "  primary: '#ff0000'",
               "  background: '#000000'"),
             file.path(d, "_brand.yml"))
  brand <- read_brand_yml(d)
  expect_equal(brand$meta$name, "Branded App")
  expect_equal(brand$color$primary, "#ff0000")
  expect_equal(brand$color$background, "#000000")
})

# --- Dependency Detection ---

test_that("e2e: R dependencies detected via renv", {
  skip_if_not_installed("renv")
  d <- tempfile(); dir.create(d)
  on.exit(unlink(d, TRUE), add = TRUE)
  writeLines(c("library(shiny)", "library(ggplot2)", "DT::datatable(mtcars)"), file.path(d, "app.R"))
  deps <- detect_r_dependencies(d)
  expect_true(all(c("shiny", "ggplot2", "DT") %in% deps))
})

test_that("e2e: Python dependencies detected from requirements.txt", {
  d <- tempfile(); dir.create(d)
  on.exit(unlink(d, TRUE), add = TRUE)
  writeLines(c("pandas>=2.0", "shiny", "numpy"), file.path(d, "requirements.txt"))
  deps <- detect_py_dependencies(d)
  expect_true(all(c("pandas", "shiny", "numpy") %in% deps))
})

# --- run_after failure must not delete a successful build ---

test_that("export keeps build output when run_after fails", {
  local_no_tauri_lookup()
  skip_if_not_installed("mockery")
  appdir <- withr::local_tempdir()
  writeLines("library(shiny); shinyApp(fluidPage(), function(input, output){})",
             file.path(appdir, "app.R"))
  destdir <- withr::local_tempdir()

  # Stub the build entrypoints to avoid real shinylive/npm work, and make
  # run_tauri_app throw to simulate a non-zero Electron exit.
  mockery::stub(export, "convert_app_to_shinylive",
                function(...) file.path(destdir, "shinylive-app"))
  mockery::stub(export, "build_tauri_app", function(...) {
    d <- file.path(destdir, "tauri-app")
    fs::dir_create(d)
    d
  })
  mockery::stub(export, "run_tauri_app",
                function(...) stop("electron exited 1"))

  expect_warning(
    export(appdir, destdir, run_after = TRUE, build = TRUE,
           overwrite = TRUE, verbose = FALSE),
    "exited with an error"
  )
  expect_true(fs::dir_exists(file.path(destdir, "tauri-app")))
})

# --- Container Version Baking ---

test_that("e2e: r-shiny container Dockerfile encodes pinned R version, sysreqs, and install.packages", {
  out <- withr::local_tempdir()

  # Create app dependencies manifest consumed by bake_dockerfile_dependencies,
  # where process_templates() reads it
  app_dir <- fs::path(out, "resources", "app")
  fs::dir_create(app_dir, recurse = TRUE)
  jsonlite::write_json(
    list(language = "r", packages = list("shiny", "ggplot2")),
    fs::path(app_dir, "dependencies.json"),
    auto_unbox = TRUE
  )

  cfg <- list(
    dependencies = list(
      r = list(version = "4.5.1"),
      system_packages = c("libfoo-dev")
    )
  )

  # Avoid network sysreqs calls; libfoo-dev still comes from config escape hatch
  local_mocked_bindings(
    query_sysreqs = function(...) character(0),
    .package = "shinytauri"
  )

  copy_and_bake_dockerfiles(
    out, "r-shiny", config = cfg, verbose = FALSE,
    dest_dir = fs::path(out, "resources", "dockerfiles"),
    dependency_file = fs::path(out, "resources", "app", "dependencies.json")
  )

  dockerfile_path <- fs::path(out, "resources", "dockerfiles", "Dockerfile")
  expect_true(fs::file_exists(dockerfile_path))
  df_lines <- readLines(dockerfile_path)

  # Base image is rocker/r-ver
  expect_true(any(grepl("rocker/r-ver", df_lines)))

  # ARG encodes the pinned R version
  expect_true(any(grepl("^ARG R_VERSION=4\\.5\\.1$", df_lines)))

  # config system_packages escape hatch reaches the apt RUN line
  expect_true(any(grepl("libfoo-dev", df_lines)))

  # R packages are installed via install.packages (not r-cran-*)
  expect_true(any(grepl("install\\.packages", df_lines)))
  expect_false(any(grepl("r-cran-", df_lines)))

  # generate_container_config encodes the runtime version as the image tag
  expect_equal(generate_container_config(cfg, "r-shiny")$container_tag, "4.5.1")
})
