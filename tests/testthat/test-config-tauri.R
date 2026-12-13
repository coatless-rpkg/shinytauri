test_that("the config declares the Tauri keys with their defaults", {
  config <- default_config()
  expect_false("nodejs" %in% names(config))
  expect_true("rust" %in% names(config))
  expect_null(config$rust$version)
  expect_true("tauri" %in% names(config$dependencies))
  expect_false("electron" %in% names(config$dependencies))
  expect_equal(SHINYTAURI_DEFAULTS$runtime_versions$tauri, "2.13.0")
  expect_false("electron" %in% names(SHINYTAURI_DEFAULTS$runtime_versions))
  expect_null(SHINYTAURI_DEFAULTS$electron_toolchain)
})

test_that("rust and dependencies.tauri settings are kept", {
  expect_no_warning(out <- validate_config(list(
    rust = list(version = "1.100.1"),
    dependencies = list(tauri = list(version = "2.13.0"))
  )))
  expect_equal(out$rust$version, "1.100.1")
  expect_equal(out$dependencies$tauri$version, "2.13.0")
})

test_that("a rust: value that is not a map is ignored with a warning", {
  for (lines in list('rust: "stable"', 'rust: "1.100.1"', "rust: 1.94",
                     c("rust:", "  - version: stable"))) {
    dir <- withr::local_tempdir()
    writeLines(lines, file.path(dir, CONFIG_FILENAME))
    w <- expect_warning(config <- read_config(dir),
                        class = "shinytauri_invalid_rust_section")
    expect_match(conditionMessage(w), "must be a map", fixed = TRUE)
    expect_equal(config$rust, list(version = NULL))
  }

  # The fix names the user's own value when it is a Rust version.
  hint <- function(line) {
    dir <- withr::local_tempdir()
    writeLines(line, file.path(dir, CONFIG_FILENAME))
    conditionMessage(expect_warning(read_config(dir),
                                    class = "shinytauri_invalid_rust_section"))
  }
  expect_match(hint('rust: "1.100.1"'), 'version: "1.100.1"', fixed = TRUE)
  expect_match(hint("rust: 1.94"), 'version: "stable"', fixed = TRUE)

  # An empty section sets nothing and is not reported.
  for (lines in list("rust:", "rust: {}", "rust: []")) {
    dir <- withr::local_tempdir()
    writeLines(lines, file.path(dir, CONFIG_FILENAME))
    expect_no_warning(config <- read_config(dir))
    expect_null(config$rust$version)
  }
})

test_that("a _shinyelectron.yml without a _shinytauri.yml warns and uses the defaults", {
  dir <- withr::local_tempdir()
  writeLines(c("app:", "  name: Old"), file.path(dir, "_shinyelectron.yml"))
  w <- expect_warning(config <- read_config(dir), class = "shinytauri_legacy_config_file")
  expect_match(conditionMessage(w), "_shinytauri.yml", fixed = TRUE)
  expect_equal(w$path, as.character(fs::path(dir, "_shinyelectron.yml")))
  expect_equal(config, default_config())

  writeLines(c("app:", "  name: New"), file.path(dir, "_shinytauri.yml"))
  expect_no_warning(config <- read_config(dir))
  expect_equal(config$app$name, "New")
})

test_that("init_config and enable_auto_updates warn about a lone _shinyelectron.yml before writing", {
  legacy <- c("app:", "  name: Sales Dashboard", "  slug: sales-dash",
              "window:", "  width: 1400")

  dir <- withr::local_tempdir()
  writeLines(legacy, file.path(dir, "_shinyelectron.yml"))
  # The warning comes before the write: leaving at the warning writes nothing.
  tryCatch(init_config(dir, verbose = FALSE),
           shinytauri_legacy_config_file = function(w) NULL)
  expect_false(file.exists(file.path(dir, "_shinytauri.yml")))
  w <- expect_warning(init_config(dir, verbose = FALSE),
                      class = "shinytauri_legacy_config_file")
  expect_equal(w$path, as.character(fs::path(dir, "_shinyelectron.yml")))
  expect_true(file.exists(file.path(dir, "_shinytauri.yml")))
  # With both files present there is nothing to say.
  expect_no_warning(init_config(dir, overwrite = TRUE, verbose = FALSE))

  dir <- withr::local_tempdir()
  writeLines(legacy, file.path(dir, "_shinyelectron.yml"))
  msgs <- character()
  w <- expect_warning(
    msgs <- testthat::capture_messages(
      enable_auto_updates(dir, owner = "me", repo = "sales")
    ),
    class = "shinytauri_legacy_config_file"
  )
  expect_equal(w$path, as.character(fs::path(dir, "_shinyelectron.yml")))
  expect_false(any(grepl("No config file found", msgs, fixed = TRUE)))
  expect_true(any(grepl("does not read .?_shinyelectron\\.yml", msgs)))
  expect_true(read_config(dir)$updates$enabled)
})

test_that("shinyelectron's nodejs and dependencies.electron keys are unknown", {
  dir <- withr::local_tempdir()
  writeLines(c("nodejs:", "  version: 22.12.0", "dependencies:", "  electron:",
               "    version: 45.5.0"), file.path(dir, "_shinytauri.yml"))
  w <- expect_warning(read_config(dir), class = "shinytauri_unknown_config_key")
  expect_equal(w$keys, c("nodejs", "dependencies.electron"))
})

test_that("init_config writes rust and documents dependencies.tauri", {
  dir <- withr::local_tempdir()
  init_config(dir, app_name = "Demo", verbose = FALSE)
  text <- readLines(file.path(dir, CONFIG_FILENAME))
  expect_contains(text, c("rust:", "#   tauri:"))
  expect_false(any(grepl("electron|nodejs|npm", text, ignore.case = TRUE)))
})

test_that("the Bioconductor hint shows the release as it is typed in the YAML", {
  # A local difference: upstream's {.val \"3.24\"} prints "\"3.24\"".
  config <- list(dependencies = list(r = list(bioconductor = "latest")))
  e <- expect_error(validate_config(config), class = "shinytauri_invalid_config")
  expect_match(conditionMessage(e), '"3.24"', fixed = TRUE)
  expect_no_match(conditionMessage(e), "\\", fixed = TRUE)
})
