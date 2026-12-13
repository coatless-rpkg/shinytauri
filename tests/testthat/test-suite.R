# --- App ids, names and descriptions ---

# A suite's apps, one per id, each with a name and a path. Pass a list to
# give an app an id that is NULL or holds several values.
apps_with <- function(ids) {
  lapply(ids, function(id) list(id = id, name = "A", path = "./a"))
}

# Write a suite on disk: `entries` are the YAML lines of `apps:`, every app
# in `ids` gets a folder under `apps/` with an app.R, and every app in
# `py_ids` one with an app.py. `strategy` is the suite's default.
local_suite_dir <- function(entries, ids, py_ids = character(0),
                            strategy = "system", env = parent.frame()) {
  dir <- withr::local_tempdir(.local_envir = env)
  writeLines(c(
    "app:", "  name: Suite", "  slug: suite",
    "build:", "  type: r-shiny", paste0("  runtime_strategy: ", strategy),
    "apps:", entries
  ), file.path(dir, CONFIG_FILENAME))
  for (id in ids) {
    dir.create(file.path(dir, "apps", id), recursive = TRUE)
    writeLines("library(shiny)\nshinyApp(ui = fluidPage(), server = function(input, output) {})",
               file.path(dir, "apps", id, "app.R"))
  }
  for (id in py_ids) {
    dir.create(file.path(dir, "apps", id), recursive = TRUE)
    writeLines("from shiny import App, ui\napp = App(ui.page_fluid(), None)",
               file.path(dir, "apps", id, "app.py"))
  }
  dir
}

test_that("ids that fit the rule pass", {
  ids <- c("a", "dashboard", "data-explorer", "A_1", "9lives", strrep("x", 64),
           "com0", "COM10", "lpt10", "console")
  expect_no_condition(result <- check_suite_app_ids(apps_with(ids)))
  expect_true(result)
})

test_that("each id the rule refuses gets its message", {
  ids <- c("dash board", "dash.board", "-dash", "_dash", "data/explorer",
           strrep("x", 65), "\u00e9", "\u212a")
  for (id in ids) {
    err <- expect_error(check_suite_app_ids(apps_with(id)),
                        class = "shinytauri_invalid_app_id", label = id)
    expect_match(conditionMessage(err), "cannot name a folder and a web address",
                 fixed = TRUE)
    expect_match(conditionMessage(err), "Use 1 to 64 letters", fixed = TRUE)
  }
})

test_that("shinylive in any case is reserved", {
  for (id in c("shinylive", "ShinyLive")) {
    err <- expect_error(check_suite_app_ids(apps_with(id)),
                        class = "shinytauri_invalid_app_id", label = id)
    expect_match(conditionMessage(err),
                 "reserved for the files every shinylive app shares", fixed = TRUE)
  }
})

test_that("Windows device names are refused", {
  for (id in c("con", "Nul", "AUX", "PRN", "COM1", "lpt9")) {
    err <- expect_error(check_suite_app_ids(apps_with(id)),
                        class = "shinytauri_invalid_app_id", label = id)
    expect_match(conditionMessage(err), "reserved file name on Windows",
                 fixed = TRUE)
  }
})

test_that("ids that differ only in case are refused", {
  err <- expect_error(check_suite_app_ids(apps_with(c("Dash", "dash"))),
                      class = "shinytauri_invalid_app_id")
  msg <- conditionMessage(err)
  expect_match(msg, "Dash", fixed = TRUE)
  expect_match(msg, "dash", fixed = TRUE)
  expect_match(msg, "differ only in case", fixed = TRUE)
})

test_that("a number, a logical or several values is not text", {
  for (id in list(2048L, TRUE, c("a", "b"))) {
    err <- expect_error(check_suite_app_ids(apps_with(list(id))),
                        class = "shinytauri_invalid_app_id",
                        label = paste(id, collapse = ", "))
    expect_match(conditionMessage(err), "is not text", fixed = TRUE)
    expect_match(conditionMessage(err), "Put it in quotes", fixed = TRUE)
  }
})

test_that("missing and equal ids are left to validate_multi_app_config", {
  expect_no_condition(check_suite_app_ids(apps_with(list(NULL))))
  expect_no_condition(check_suite_app_ids(apps_with("")))
  expect_no_condition(check_suite_app_ids(apps_with(c("dash", "dash"))))
})

test_that("a name that is not one piece of text, or a description that is not one value, stops", {
  cases <- list(
    list(field = "name", app = list(id = "dash", name = c("A", "B"), path = "./a")),
    list(field = "name", app = list(id = "dash", name = NA, path = "./a")),
    list(field = "description",
         app = list(id = "dash", name = "A", path = "./a", description = list())),
    list(field = "description",
         app = list(id = "dash", name = "A", path = "./a",
                    description = NA_character_))
  )
  for (case in cases) {
    err <- expect_error(check_suite_app_ids(list(case$app)),
                        class = "shinytauri_invalid_app_field", label = case$field)
    expect_match(conditionMessage(err),
                 paste0("'s ", case$field, " must be one piece of text"),
                 fixed = TRUE)
  }
})

test_that("check_suite_app_ids refuses a name that is not text", {
  for (name in list(2048L, TRUE)) {
    err <- expect_error(
      check_suite_app_ids(list(list(id = "dash", name = name, path = "./a"))),
      class = "shinytauri_invalid_app_field", label = as.character(name)
    )
    expect_match(conditionMessage(err), "name: '2024'", fixed = TRUE)
  }
})

test_that("a YAML id: 2048 stops the export with a hint", {
  dir <- local_suite_dir(
    c("  - id: 2048", "    name: Game", "    path: apps/game",
      "  - id: two", "    name: Two", "    path: apps/two"),
    ids = c("game", "two")
  )
  config <- read_config(dir)
  destdir <- file.path(withr::local_tempdir(), "out")

  err <- expect_error(
    export_multi_app(dir, destdir, config, build = FALSE, verbose = FALSE),
    class = "shinytauri_invalid_app_id"
  )
  expect_match(conditionMessage(err), "Put it in quotes", fixed = TRUE)
  expect_false(dir.exists(destdir))
})

# A suite of two system R apps whose first, `one`, has the YAML lines
# `fields` besides its id and path.
local_fields_suite <- function(fields, env = parent.frame()) {
  local_suite_dir(
    c("  - id: one", paste0("    ", fields), "    path: apps/one",
      "  - id: two", "    name: Two", "    path: apps/two"),
    ids = c("one", "two"), env = env
  )
}

# Export a suite whose first app has the YAML line `name_line`, and expect
# the name check to stop it before anything is written.
expect_name_stops_export <- function(name_line) {
  # Were the check to let the name through, the export would go on to look
  # up Tauri, check the repositories and query Posit Package Manager.
  local_no_tauri_lookup()
  local_no_repo_check()
  local_mocked_bindings(query_sysreqs = function(...) character(0))
  dir <- local_fields_suite(name_line)
  destdir <- file.path(withr::local_tempdir(), "out")

  err <- expect_error(
    export_multi_app(dir, destdir, read_config(dir), build = FALSE, verbose = FALSE),
    class = "shinytauri_invalid_app_field", label = name_line
  )
  expect_match(conditionMessage(err), "must be one piece of text", fixed = TRUE,
               label = name_line)
  expect_match(conditionMessage(err), "name: '2024'", fixed = TRUE,
               label = name_line)
  expect_false(dir.exists(destdir), label = name_line)
}

test_that("a numeric description is written as text", {
  local_no_tauri_lookup()
  skip_if_not_installed("renv")
  local_no_repo_check()
  # Staging writes dependencies.json, which would query Posit Package Manager.
  local_mocked_bindings(query_sysreqs = function(...) character(0))
  dir <- local_fields_suite(c("name: One", "description: 7"))
  config <- read_config(dir)
  destdir <- file.path(withr::local_tempdir(), "out")

  export_multi_app(dir, destdir, config, build = FALSE, verbose = FALSE)

  manifest <- readLines(file.path(destdir, "apps-manifest.json"))
  expect_true(any(grepl("\"description\": \"7\"", manifest, fixed = TRUE)))
})

test_that("a numeric name stops with a hint to quote it", {
  expect_name_stops_export("name: 2048")
})

test_that("names YAML reads as a logical or a decimal stop with the hint", {
  # YAML 1.1 reads NO and yes as logicals, and 1.10 as the number 1.1.
  for (name_line in c("name: NO", "name: yes", "name: 1.10")) {
    expect_name_stops_export(name_line)
  }
})

# A suite of two bundled Python apps, `one` named '2048' in its YAML and `two`,
# each pinning shiny to the version given.
local_bundled_py_suite <- function(pin_one, pin_two, env = parent.frame()) {
  dir <- local_suite_dir(
    c("  - id: one", "    name: '2048'", "    path: apps/one", "    type: py-shiny",
      "  - id: two", "    name: Two", "    path: apps/two", "    type: py-shiny"),
    ids = character(0), py_ids = c("one", "two"), strategy = "bundled", env = env
  )
  writeLines(paste0("shiny==", pin_one), file.path(dir, "apps", "one", "requirements.txt"))
  writeLines(paste0("shiny==", pin_two), file.path(dir, "apps", "two", "requirements.txt"))
  dir
}

test_that("a bundled Python app named '2048' resolves its packages", {
  dir <- local_bundled_py_suite("1.0.0", "1.0.0")

  deps <- resolve_suite_dependencies(dir, "r-shiny", read_config(dir),
                                     verbose = FALSE)

  expect_named(deps, c("one", "two"))
  expect_identical(deps$one$requirements, "shiny==1.0.0")
})

test_that("a pin conflict names a bundled Python app named '2048'", {
  dir <- local_bundled_py_suite("1.0.0", "1.1.0")
  destdir <- file.path(withr::local_tempdir(), "out")

  err <- expect_error(
    export_multi_app(dir, destdir, read_config(dir), build = FALSE, verbose = FALSE),
    class = "shinytauri_python_pin_conflict"
  )
  expect_match(conditionMessage(err), "==1.0.0 in 2048", fixed = TRUE)
  expect_match(conditionMessage(err), "==1.1.0 in Two", fixed = TRUE)
  expect_false(dir.exists(destdir))
})

# --- R and Python shinylive assets ---

# The types and strategies of a suite with an R and a Python shinylive app.
mixed_live_types <- c("r-shiny", "py-shiny")
mixed_live_strategies <- c("shinylive", "shinylive")

# Mock the two readers of the shinylive assets version.
local_assets_versions <- function(r, py, env = parent.frame()) {
  testthat::local_mocked_bindings(
    r_shinylive_assets_version = function() r,
    py_shinylive_assets_version = function() py,
    .env = env
  )
}

# Readers that fail the test if the check calls them.
local_assets_unread <- function(env = parent.frame()) {
  testthat::local_mocked_bindings(
    r_shinylive_assets_version = function() stop("R's version was read"),
    py_shinylive_assets_version = function() stop("Python's version was read"),
    .env = env
  )
}

test_that("differing assets stop a mixed suite", {
  local_assets_versions("0.10.12", "0.10.8")

  err <- expect_error(
    check_shinylive_assets(mixed_live_types, mixed_live_strategies),
    class = "shinytauri_shinylive_assets_differ"
  )
  msg <- conditionMessage(err)
  expect_match(msg, "R and Python shinylive apps in one suite need the same shinylive assets.",
               fixed = TRUE)
  expect_match(msg, "R's shinylive package uses assets 0.10.12; Python's uses 0.10.8.",
               fixed = TRUE)
  expect_match(msg, "SHINYLIVE_ASSETS_VERSION=0.10.8", fixed = TRUE)
})

test_that("matching assets pass", {
  local_assets_versions("0.10.8", "0.10.8")

  expect_no_condition(
    result <- check_shinylive_assets(mixed_live_types, mixed_live_strategies)
  )
  expect_true(result)
})

test_that("an unreadable version warns and goes on", {
  local_assets_versions(NULL, "0.10.8")

  w <- expect_warning(
    result <- check_shinylive_assets(mixed_live_types, mixed_live_strategies),
    class = "shinytauri_shinylive_assets_unknown"
  )
  expect_match(conditionMessage(w),
               "Could not read the shinylive assets version that R's shinylive package uses.",
               fixed = TRUE)
  expect_true(result)
})

test_that("one language is not checked", {
  local_assets_unread()

  expect_no_condition(
    check_shinylive_assets(c("r-shiny", "r-shiny"), mixed_live_strategies)
  )
  expect_no_condition(
    check_shinylive_assets(c("py-shiny", "py-shiny"), mixed_live_strategies)
  )
})

test_that("a Python app that is not shinylive is not checked", {
  local_assets_unread()

  expect_no_condition(
    check_shinylive_assets(mixed_live_types, c("shinylive", "system"))
  )
})

test_that("the R version is shinylive's, or NULL", {
  mockery::stub(r_shinylive_assets_version, "shinylive::assets_version", "0.10.12")
  expect_equal(r_shinylive_assets_version(), "0.10.12")

  mockery::stub(r_shinylive_assets_version, "shinylive::assets_version",
                function() stop("there is no shinylive package"))
  expect_null(r_shinylive_assets_version())
})

test_that("the Python version is the CLI's last line", {
  rec <- new.env()
  mockery::stub(py_shinylive_assets_version, "Sys.which", "/x/shinylive")
  mockery::stub(py_shinylive_assets_version, "processx::run",
                function(command, args, ...) {
                  rec$command <- command
                  rec$args <- args
                  rec$options <- list(...)
                  list(status = 0L, stdout = "note\n0.10.8\n\n")
                })

  expect_equal(py_shinylive_assets_version(), "0.10.8")
  expect_equal(rec$command, "shinylive")
  expect_equal(rec$args, c("assets", "version"))
  expect_false(rec$options$error_on_status)
  expect_equal(rec$options$timeout, 60)
  expect_false("LD_LIBRARY_PATH" %in% names(rec$options$env))
})

test_that("without the CLI, python -m shinylive is run", {
  rec <- new.env()
  local_mocked_bindings(find_python_command = function() "/py/python3")
  mockery::stub(py_shinylive_assets_version, "Sys.which", "")
  mockery::stub(py_shinylive_assets_version, "processx::run",
                function(command, args, ...) {
                  rec$command <- command
                  rec$args <- args
                  list(status = 0L, stdout = "0.10.8\n")
                })

  expect_equal(py_shinylive_assets_version(), "0.10.8")
  expect_equal(rec$command, "/py/python3")
  expect_equal(rec$args, c("-m", "shinylive", "assets", "version"))
})

test_that("a failed Python read is NULL", {
  mockery::stub(py_shinylive_assets_version, "Sys.which", "/x/shinylive")
  mockery::stub(py_shinylive_assets_version, "processx::run",
                list(status = 1L, stdout = "0.10.8\n"))
  expect_null(py_shinylive_assets_version())

  # A program that cannot start throws, even with error_on_status = FALSE.
  mockery::stub(py_shinylive_assets_version, "processx::run",
                function(...) stop("cannot start the program"))
  expect_null(py_shinylive_assets_version())
})

test_that("no Python is an unreadable version", {
  rec <- new.env()
  rec$runs <- 0
  local_mocked_bindings(find_python_command = function() NULL)
  mockery::stub(py_shinylive_assets_version, "Sys.which", "")
  mockery::stub(py_shinylive_assets_version, "processx::run", function(...) {
    rec$runs <- rec$runs + 1
    list(status = 0L, stdout = "0.10.8\n")
  })

  expect_null(py_shinylive_assets_version())
  expect_equal(rec$runs, 0)

  # The check reads Python's version through the copy stubbed above.
  local_mocked_bindings(
    r_shinylive_assets_version = function() "0.10.8",
    py_shinylive_assets_version = py_shinylive_assets_version
  )
  w <- expect_warning(
    check_shinylive_assets(mixed_live_types, mixed_live_strategies),
    class = "shinytauri_shinylive_assets_unknown"
  )
  expect_match(conditionMessage(w), "Python's", fixed = TRUE)
  expect_equal(rec$runs, 0)
})

test_that("export_multi_app checks the assets before staging", {
  local_assets_versions("0.10.12", "0.10.8")
  dir <- local_suite_dir(
    c("  - id: r-about", "    name: R About", "    path: apps/r-about",
      "  - id: py-about", "    name: Python About", "    path: apps/py-about",
      "    type: py-shiny"),
    ids = "r-about", py_ids = "py-about", strategy = "shinylive"
  )
  config <- read_config(dir)
  destdir <- file.path(withr::local_tempdir(), "out")

  expect_error(
    export_multi_app(dir, destdir, config, build = FALSE, verbose = FALSE),
    class = "shinytauri_shinylive_assets_differ"
  )
  expect_false(dir.exists(destdir))
})

# --- The rules R shares with the wrapper ---

# The lines of the apps-manifest.json that export_multi_app(build = FALSE)
# writes for the suite of inst/tauri/wrapper/tests/fixtures/apps-manifest-suite.json:
# `live`, a shinylive app whose conversion is faked; `dash`, a system R app
# whose YAML name is the text '2048'; and `box`, an R container app.
fixture_suite_manifest_lines <- function() {
  local_no_tauri_lookup()
  local_no_r_lookup()
  local_no_repo_check()
  local_mocked_bindings(
    convert_shiny_to_shinylive = function(appdir, output_dir, subdir = NULL,
                                          overwrite = FALSE, verbose = TRUE) {
      fs::dir_create(fs::path(output_dir, "shinylive"), recurse = TRUE)
      fs::dir_create(fs::path(output_dir, subdir), recurse = TRUE)
      writeLines("<html></html>", fs::path(output_dir, subdir, "index.html"))
      fs::path_abs(output_dir)
    },
    # Staging writes dependencies.json, which would query Posit Package Manager.
    query_sysreqs = function(...) character(0),
    validate_container_available = function(...) "docker"
  )
  dir <- withr::local_tempdir()
  writeLines(c(
    "app:", "  name: Fixture Suite", "  slug: fixture-suite",
    "build:", "  type: r-shiny", "  runtime_strategy: system",
    "container:", "  image: rocker/shiny",
    "apps:",
    "  - id: live", "    name: Live", "    path: apps/live",
    "    runtime_strategy: shinylive",
    "  - id: dash", "    name: '2048'", "    path: apps/dash",
    "  - id: box", "    name: Box", "    path: apps/box",
    "    runtime_strategy: container"
  ), file.path(dir, CONFIG_FILENAME))
  for (id in c("live", "dash", "box")) {
    dir.create(file.path(dir, "apps", id), recursive = TRUE)
    writeLines("library(shiny)\nshinyApp(ui = fluidPage(), server = function(input, output) {})",
               file.path(dir, "apps", id, "app.R"))
  }
  destdir <- file.path(withr::local_tempdir(), "out")
  export_multi_app(dir, destdir, read_config(dir), build = FALSE, verbose = FALSE)
  readLines(file.path(destdir, "apps-manifest.json"))
}

# The problems read_suite_manifest() finds in the JSON text `json`.
manifest_problems <- function(json) {
  path <- withr::local_tempfile(fileext = ".json")
  writeLines(json, path)
  read_suite_manifest(path)$problems
}

# A manifest with schema version "2" and the apps whose JSON texts are given.
manifest_of <- function(...) {
  paste0('{"schema_version":"2","apps":[', paste(c(...), collapse = ","), "]}")
}

test_that("the folder rule matches the shared table", {
  path <- wrapper_fixture("serve-paths.tsv")
  skip_if(path == "", "serve-paths.tsv is not in the installed package")
  rows <- utils::read.delim(path, quote = "", colClasses = "character",
                            na.strings = character(), encoding = "UTF-8")
  expect_named(rows, c("value", "folder"))
  expect_gt(nrow(rows), 0)
  for (i in seq_len(nrow(rows))) {
    value <- rows$value[[i]]
    folder <- if (nzchar(rows$folder[[i]])) rows$folder[[i]]
    expect_identical(suite_resource_path(value), folder,
                     label = encodeString(value, quote = '"'))
  }
})

test_that("the apps-manifest fixture is what R writes", {
  committed <- wrapper_fixture("apps-manifest-suite.json")
  skip_if(committed == "", "apps-manifest-suite.json is not in the installed package")
  skip_if_not_installed("renv")
  expect_identical(fixture_suite_manifest_lines(), readLines(committed))
})

test_that("R refuses the manifests the wrapper refuses", {
  live <- '{"id":"a","name":"A","runtime_strategy":"shinylive"}'
  cases <- list(
    # apps missing, not an array, or empty
    c('{"schema_version":"2"}', "apps must be a list of one or more apps"),
    c('{"apps":{"a":{}}}', "apps must be a list of one or more apps"),
    c('{"apps":"a"}', "apps must be a list of one or more apps"),
    c('{"apps":[]}', "apps must be a list of one or more apps"),
    c("[1]", "apps must be a list of one or more apps"),
    # No text id
    c(manifest_of('{"name":"A","runtime_strategy":"shinylive"}'), "app 1 has no text id"),
    c(manifest_of(live, '{"id":7,"name":"B","runtime_strategy":"shinylive"}'),
      "app 2 has no text id"),
    c(manifest_of('{"id":null,"name":"A","runtime_strategy":"shinylive"}'),
      "app 1 has no text id"),
    # No text name
    c(manifest_of('{"id":"a","runtime_strategy":"shinylive"}'), 'app "a" has no text name'),
    c(manifest_of('{"id":"a","name":["A"],"runtime_strategy":"shinylive"}'),
      'app "a" has no text name'),
    # A member that must be text is not
    c(manifest_of('{"id":"a","name":"A","type":3,"runtime_strategy":"shinylive"}'),
      'app "a": type is not text'),
    c(manifest_of('{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"kind":3}}'),
      'app "a": serve.kind is not text'),
    c(paste0('{"schema_version":"2","default_type":3,"apps":[', live, "]}"),
      "default_type is not text"),
    # serve present and not an object
    c(manifest_of('{"id":"a","name":"A","runtime_strategy":"shinylive","serve":"x"}'),
      'app "a": serve is not an object'),
    # id breaks the id rule
    c(manifest_of('{"id":"a b","name":"A","runtime_strategy":"shinylive"}'),
      'app "a b": id cannot name a folder and a web address'),
    c(manifest_of('{"id":"ShinyLive","name":"A","runtime_strategy":"shinylive"}'),
      'app "ShinyLive": id is reserved for the files every shinylive app shares'),
    c(manifest_of('{"id":"con","name":"A","runtime_strategy":"shinylive"}'),
      'app "con": id is a reserved file name on Windows'),
    # serve.subdir breaks the id rule
    c(manifest_of('{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"subdir":"x/y"}}'),
      'app "a": serve.subdir "x/y" cannot name a folder and a web address'),
    c(manifest_of('{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"subdir":"shinylive"}}'),
      'app "a": serve.subdir "shinylive" is reserved for the files every shinylive app shares'),
    c(manifest_of('{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"subdir":"LPT1"}}'),
      'app "a": serve.subdir "LPT1" is a reserved file name on Windows'),
    # Two ids equal ignoring case
    c(manifest_of(live, '{"id":"A","name":"B","runtime_strategy":"shinylive"}'),
      'apps "a" and "A" have ids equal ignoring case'),
    c(manifest_of(live, live), 'apps "a" and "a" have ids equal ignoring case'),
    # Unknown kind
    c(manifest_of('{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"kind":"wasm"}}'),
      'app "a": serve.kind "wasm" is not shinylive, container or native'),
    # Kind and strategy disagree
    c(manifest_of('{"id":"a","name":"A","runtime_strategy":"system","serve":{"kind":"shinylive"}}'),
      'app "a": kind "shinylive" does not fit runtime_strategy "system"'),
    c(manifest_of('{"id":"a","name":"A","serve":{"kind":"native","path":"src/apps/a"}}'),
      'app "a": kind "native" does not fit runtime_strategy none'),
    # a folder value outside the app folders
    c(manifest_of('{"id":"a","name":"A","runtime_strategy":"system","serve":{"path":"src"}}'),
      'app "a": serve.path "src" does not name a folder under resources'),
    c(manifest_of('{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"site":"../site"}}'),
      'app "a": serve.site "../site" does not name a folder under resources'),
    c(manifest_of('{"id":"a","name":"A","runtime_strategy":"container","path":"/apps/a"}'),
      'app "a": path "/apps/a" does not name a folder under resources'),
    # A native or container app with no folder
    c(manifest_of('{"id":"a","name":"A","runtime_strategy":"system"}'),
      'app "a": no serve.path, serve.site or path'),
    # Two shinylive sites
    c(manifest_of(
      '{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"site":"src/one"}}',
      '{"id":"b","name":"B","runtime_strategy":"shinylive","serve":{"site":"src/two"}}'
    ), 'apps "a" and "b" name different shinylive sites')
  )
  for (case in cases) {
    expect_identical(manifest_problems(case[[1]]), case[[2]], label = case[[1]])
    # The same rules on the parsed manifest
    parsed <- jsonlite::parse_json(case[[1]], simplifyVector = FALSE)
    expect_identical(suite_manifest_problems(parsed), case[[2]], label = case[[1]])
  }

  # The two reasons that carry a reader's message
  problems <- read_suite_manifest(file.path(withr::local_tempdir(), "nope.json"))$problems
  expect_length(problems, 1)
  expect_match(problems, "^cannot be read: ")
  problems <- manifest_problems("{")
  expect_length(problems, 1)
  expect_match(problems, "^not valid JSON: ")

  # jsonlite reads comments and skips a byte-order mark, while the wrapper's
  # JSON reader refuses both, so each of these is the one-app manifest below
  # with one hand edit, and each gets one line of the parser's message.
  one_app <- '{"schema_version":"2","apps":[{"id":"a","name":"A","runtime_strategy":"shinylive"}]}'
  with_bom <- withr::local_tempfile(fileext = ".json")
  writeBin(c(as.raw(c(0xef, 0xbb, 0xbf)), charToRaw(one_app)), with_bom)
  strict <- list(
    "a // comment" = manifest_problems(paste0("// added by hand\n", one_app)),
    "a /* */ comment" = manifest_problems(
      sub('"apps":', '/* one app */ "apps":', one_app, fixed = TRUE)
    ),
    "a byte-order mark" = read_suite_manifest(with_bom)$problems
  )
  for (case in names(strict)) {
    expect_identical(length(strict[[case]]), 1L, label = paste("problems with", case))
    expect_match(strict[[case]], "^not valid JSON: [^\n]+$", label = case)
  }

  # Only an empty apps is refused, so one app passes, and a JSON null reads
  # as missing.
  expect_identical(manifest_problems(one_app), character(0))
  expect_identical(suite_manifest_problems(jsonlite::parse_json(one_app, simplifyVector = FALSE)),
                   character(0))
  expect_identical(manifest_problems(manifest_of(
    '{"id":"a","name":"A","description":null,"icon":null,"type":null,"serve":null,"runtime_strategy":"shinylive"}'
  )), character(0))
})

test_that("an R-written manifest resolves", {
  path <- wrapper_fixture("apps-manifest-suite.json")
  skip_if(path == "", "apps-manifest-suite.json is not in the installed package")

  manifest <- read_suite_manifest(path)

  expect_identical(manifest$problems, character(0))
  expect_identical(vapply(manifest$apps, function(app) app$kind, character(1)),
                   c("shinylive", "native", "container"))
  expect_identical(lapply(manifest$apps, function(app) app$folder),
                   list(NULL, "apps/dash", "apps/box"))
  expect_identical(manifest$site, "shinylive-site")
  expect_identical(manifest$apps[[1]]$subdir, "live")
})
