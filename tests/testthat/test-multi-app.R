test_that("is_multi_app detects multi-app config", {
  config_multi <- list(apps = list(
    list(id = "app1", name = "App 1", path = "./apps/app1"),
    list(id = "app2", name = "App 2", path = "./apps/app2")
  ))
  config_single <- list(app = list(name = "Single App"))

  expect_true(is_multi_app(config_multi))
  expect_false(is_multi_app(config_single))
  expect_false(is_multi_app(list()))
})

test_that("validate_multi_app_config validates app entries", {
  tmpdir <- tempfile(); dir.create(tmpdir)
  dir.create(file.path(tmpdir, "apps", "app1"), recursive = TRUE)
  writeLines("library(shiny)", file.path(tmpdir, "apps", "app1", "app.R"))
  dir.create(file.path(tmpdir, "apps", "app2"), recursive = TRUE)
  writeLines("library(shiny)", file.path(tmpdir, "apps", "app2", "app.R"))
  on.exit(unlink(tmpdir, recursive = TRUE), add = TRUE)

  config <- list(
    build = list(type = "r-shiny"),
    apps = list(
      list(id = "app1", name = "App 1", path = "./apps/app1"),
      list(id = "app2", name = "App 2", path = "./apps/app2")
    )
  )

  expect_silent(validate_multi_app_config(config, tmpdir))
})

test_that("validate_multi_app_config errors on missing app dir", {
  tmpdir <- tempfile(); dir.create(tmpdir)
  on.exit(unlink(tmpdir, recursive = TRUE), add = TRUE)

  config <- list(
    build = list(type = "r-shiny"),
    apps = list(
      list(id = "app1", name = "App 1", path = "./apps/missing")
    )
  )

  expect_error(validate_multi_app_config(config, tmpdir), "does not exist")
})

test_that("validate_multi_app_config errors on duplicate ids", {
  tmpdir <- tempfile(); dir.create(tmpdir)
  dir.create(file.path(tmpdir, "apps", "app1"), recursive = TRUE)
  writeLines("library(shiny)", file.path(tmpdir, "apps", "app1", "app.R"))
  on.exit(unlink(tmpdir, recursive = TRUE), add = TRUE)

  config <- list(
    build = list(type = "r-shiny"),
    apps = list(
      list(id = "myapp", name = "App 1", path = "./apps/app1"),
      list(id = "myapp", name = "App 2", path = "./apps/app1")
    )
  )

  expect_error(validate_multi_app_config(config, tmpdir), "Duplicate")
})

test_that("resolve_app_type uses per-app override or default", {
  config <- list(build = list(type = "r-shiny"))
  app_no_type <- list(id = "a", name = "A", path = ".")
  app_with_type <- list(id = "b", name = "B", path = ".", type = "py-shiny")

  expect_equal(resolve_app_type(app_no_type, config), "r-shiny")
  expect_equal(resolve_app_type(app_with_type, config), "py-shiny")
})

test_that("resolve_app_type maps legacy per-app r-shinylive with a deprecation warning", {
  config <- list(build = list(type = "r-shiny"))
  app <- list(id = "a", name = "A", path = ".", type = "r-shinylive")

  expect_warning(
    resolve_app_type(app, config),
    class = "shinytauri_deprecated_app_type"
  )
  expect_equal(
    suppressWarnings(resolve_app_type(app, config)),
    "r-shiny"
  )
})

test_that("resolve_app_strategy falls back through app > suite > default", {
  # Explicit per-app strategy wins
  app_explicit <- list(id = "a", name = "A", path = ".",
                      type = "r-shiny", runtime_strategy = "bundled")
  config_default <- list(build = list(type = "r-shiny", runtime_strategy = "system"))
  expect_equal(resolve_app_strategy(app_explicit, config_default), "bundled")

  # Suite strategy when app does not set one
  app_plain <- list(id = "b", name = "B", path = ".", type = "r-shiny")
  expect_equal(resolve_app_strategy(app_plain, config_default), "system")

  # shinylive default when nothing is set
  config_empty <- list(build = list(type = "r-shiny"))
  expect_equal(resolve_app_strategy(app_plain, config_empty), "shinylive")
})

test_that("resolve_app_strategy treats legacy per-app r-shinylive as shinylive", {
  config <- list(build = list(type = "r-shiny", runtime_strategy = "system"))
  app_legacy <- list(id = "a", name = "A", path = ".", type = "r-shinylive")

  expect_equal(suppressWarnings(resolve_app_strategy(app_legacy, config)), "shinylive")
})

test_that("export_multi_app emits serve descriptors for native and container apps", {
  local_no_tauri_lookup()
  local_no_r_lookup()
  local_mocked_bindings(validate_container_available = function(...) "docker")
  skip_if_not_installed("renv")
  local_no_repo_check()
  local_no_sysreqs_lookup()

  appdir <- withr::local_tempdir()
  dir.create(file.path(appdir, "apps", "dash"), recursive = TRUE)
  dir.create(file.path(appdir, "apps", "box"), recursive = TRUE)
  writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})",
             file.path(appdir, "apps", "dash", "app.R"))
  writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})",
             file.path(appdir, "apps", "box", "app.R"))

  config <- list(
    app = list(name = "Suite", version = "1.0.0"),
    build = list(type = "r-shiny", runtime_strategy = "system"),
    apps = list(
      list(id = "dash", name = "Dashboard", path = "./apps/dash"),
      list(id = "box",  name = "Boxed",     path = "./apps/box",
           runtime_strategy = "container")
    )
  )

  destdir <- file.path(withr::local_tempdir(), "out")
  export_multi_app(appdir = appdir, destdir = destdir, config = config,
                   app_name = "Suite", runtime_strategy = "system",
                   build = FALSE, overwrite = TRUE, verbose = FALSE)

  manifest_path <- fs::path(destdir, "apps-manifest.json")
  expect_true(fs::file_exists(manifest_path))

  manifest <- jsonlite::fromJSON(manifest_path, simplifyVector = FALSE)
  expect_equal(manifest$schema_version, "2")

  # Ordering preserved.
  ids <- vapply(manifest$apps, function(a) a$id, character(1))
  expect_equal(ids, c("dash", "box"))

  # Native serve descriptor; no stray top-level path.
  dash <- manifest$apps[[1]]
  expect_null(dash$path)
  expect_equal(dash$serve$kind, "native")
  expect_equal(dash$serve$path, "src/apps/dash")
  expect_equal(dash$serve$runtime_strategy, "system")

  # Container serve descriptor.
  box <- manifest$apps[[2]]
  expect_null(box$path)
  expect_equal(box$serve$kind, "container")
  expect_equal(box$serve$path, "src/apps/box")
  expect_null(box$serve$runtime_strategy)
})

test_that("export_multi_app: runtime_strategy argument overrides the suite config default", {
  local_no_tauri_lookup()
  local_no_r_lookup()
  local_mocked_bindings(validate_container_available = function(...) "docker")
  skip_if_not_installed("renv")
  local_no_repo_check()
  local_no_sysreqs_lookup()

  appdir <- withr::local_tempdir()
  dir.create(file.path(appdir, "apps", "dash"), recursive = TRUE)
  writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})",
             file.path(appdir, "apps", "dash", "app.R"))

  # The config pins a native strategy, but the caller passes a different one.
  # The argument must win for apps that set no per-app strategy, exactly as it
  # does for single apps. Before the fix the pinned "system" leaked through
  # resolve_app_strategy() and every suite app was staged as native, so the
  # shinylive/container/etc. suite variants were really system builds.
  config <- list(
    app = list(name = "Suite", version = "1.0.0"),
    build = list(type = "r-shiny", runtime_strategy = "system"),
    apps = list(list(id = "dash", name = "Dashboard", path = "./apps/dash"))
  )

  destdir <- file.path(withr::local_tempdir(), "out")
  export_multi_app(appdir = appdir, destdir = destdir, config = config,
                   app_name = "Suite", runtime_strategy = "container",
                   build = FALSE, overwrite = TRUE, verbose = FALSE)

  manifest <- jsonlite::fromJSON(fs::path(destdir, "apps-manifest.json"),
                                 simplifyVector = FALSE)
  dash <- manifest$apps[[1]]
  expect_equal(dash$serve$kind, "container")
  expect_false(identical(dash$serve$runtime_strategy, "system"))
})

# --- Integration Tests ---

test_that("export detects multi-app and copies all apps", {
  local_no_tauri_lookup()
  skip_if_not_installed("renv")
  local_no_repo_check()
  local_no_sysreqs_lookup()
  tmpdir <- tempfile(); dir.create(tmpdir)
  dir.create(file.path(tmpdir, "apps", "dash"), recursive = TRUE)
  dir.create(file.path(tmpdir, "apps", "admin"), recursive = TRUE)
  writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})",
             file.path(tmpdir, "apps", "dash", "app.R"))
  writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})",
             file.path(tmpdir, "apps", "admin", "app.R"))

  yaml::write_yaml(list(
    app = list(name = "Test Suite", slug = "test-suite", version = "1.0.0"),
    build = list(type = "r-shiny", runtime_strategy = "system"),
    apps = list(
      list(id = "dash", name = "Dashboard", path = "./apps/dash"),
      list(id = "admin", name = "Admin", path = "./apps/admin")
    )
  ), file.path(tmpdir, "_shinytauri.yml"))

  outdir <- tempfile()
  on.exit(unlink(c(tmpdir, outdir), recursive = TRUE), add = TRUE)

  # build = FALSE exercises multi-app detection and the app-copy step without
  # a real build.
  result <- export(appdir = tmpdir, destdir = outdir, build = FALSE,
                   sign = FALSE, verbose = FALSE)

  expect_true(fs::dir_exists(fs::path(outdir, "apps", "dash")))
  expect_true(fs::dir_exists(fs::path(outdir, "apps", "admin")))
  expect_true(fs::file_exists(fs::path(outdir, "apps", "dash", "app.R")))
})

# --- run_after failure must not delete a successful build (multi-app) ---

test_that("export_multi_app keeps build output when run_after fails", {
  skip_if_not_installed("renv")
  local_no_tauri_lookup()
  skip_if_not_installed("mockery")
  local_no_repo_check()
  local_no_sysreqs_lookup()

  # Build a minimal multi-app fixture that passes validate_multi_app_config.
  appdir <- withr::local_tempdir()
  dir.create(file.path(appdir, "apps", "dash"), recursive = TRUE)
  dir.create(file.path(appdir, "apps", "admin"), recursive = TRUE)
  writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})",
             file.path(appdir, "apps", "dash", "app.R"))
  writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})",
             file.path(appdir, "apps", "admin", "app.R"))

  yaml::write_yaml(list(
    app = list(name = "Test Suite", version = "1.0.0"),
    build = list(type = "r-shiny", runtime_strategy = "system"),
    apps = list(
      list(id = "dash",  name = "Dashboard", path = "./apps/dash"),
      list(id = "admin", name = "Admin",     path = "./apps/admin")
    )
  ), file.path(appdir, "_shinytauri.yml"))

  config <- read_config(appdir)
  destdir <- withr::local_tempdir()

  # Stub build_multi_app to avoid a real build; simulate a
  # successful build by creating the expected tauri-app directory.
  mockery::stub(export_multi_app, "build_multi_app", function(...) {
    d <- file.path(destdir, "tauri-app")
    fs::dir_create(d)
    d
  })
  # Stub run_tauri_app to simulate an app that exits with an error.
  mockery::stub(export_multi_app, "run_tauri_app",
                function(...) stop("app exited 1"))

  expect_warning(
    export_multi_app(
      appdir          = appdir,
      destdir         = destdir,
      config          = config,
      app_name        = "Test Suite",
      runtime_strategy = NULL,
      sign            = FALSE,
      platform        = NULL,
      arch            = NULL,
      icon            = NULL,
      overwrite       = TRUE,
      build           = TRUE,
      run_after       = TRUE,
      open_after      = FALSE,
      verbose         = FALSE
    ),
    "exited with an error"
  )

  # The build directory must survive the failed run_tauri_app call.
  expect_true(fs::dir_exists(file.path(destdir, "tauri-app")))
})

test_that("build_multi_app aborts multi-platform when any app resolves to a native bundled strategy", {
  skip_if_not_installed("mockery")

  apps_dir <- withr::local_tempdir()
  output_dir <- file.path(withr::local_tempdir(), "tauri-app")

  # Suite default is shinylive; only the per-app override is bundled.
  config <- list(
    build = list(type = "r-shiny"),
    apps = list(
      list(id = "dash",   name = "Dash",   path = "./apps/dash"),
      list(id = "report", name = "Report", path = "./apps/report",
           runtime_strategy = "bundled")
    )
  )
  apps_manifest <- list(
    list(id = "dash", name = "Dash", path = "src/apps/dash",
         type = "r-shiny", runtime_strategy = "shinylive"),
    list(id = "report", name = "Report", path = "src/apps/report",
         type = "r-shiny", runtime_strategy = "bundled")
  )

  # Stub everything after the guard so that, absent the fix, build_multi_app
  # would complete without error (making the missing abort observable).
  mockery::stub(build_multi_app, "process_templates", function(...) invisible(TRUE))
  mockery::stub(build_multi_app, "build_for_platforms", function(...) invisible(TRUE))

  expect_error(
    build_multi_app(
      apps_dir = apps_dir, output_dir = output_dir, app_name = "Suite",
      apps_manifest = apps_manifest, default_type = "r-shiny",
      runtime_strategy = "shinylive", sign = FALSE,
      platform = c("win", "mac"), arch = "x64", icon = NULL,
      config = config, overwrite = TRUE, verbose = FALSE
    ),
    "only one platform"
  )
})

test_that("export rejects a one-app apps: suite with a clear error", {
  local_no_tauri_lookup()
  appdir <- withr::local_tempdir()
  dir.create(file.path(appdir, "apps", "solo"), recursive = TRUE)
  writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})",
             file.path(appdir, "apps", "solo", "app.R"))
  yaml::write_yaml(list(
    app = list(name = "Solo Suite"),
    build = list(type = "r-shiny"),
    apps = list(
      list(id = "solo", name = "Solo", path = "./apps/solo")
    )
  ), file.path(appdir, "_shinytauri.yml"))

  destdir <- file.path(withr::local_tempdir(), "out")
  err <- expect_error(
    export(appdir = appdir, destdir = destdir, build = FALSE, verbose = FALSE),
    class = "shinytauri_one_app_suite"
  )
  expect_match(conditionMessage(err), "2 apps", fixed = TRUE)
})

test_that("export() names a suite entry without an id in readable words", {
  local_no_tauri_lookup()
  appdir <- withr::local_tempdir()
  for (id in c("one", "two")) {
    dir.create(file.path(appdir, "apps", id), recursive = TRUE)
    writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})",
               file.path(appdir, "apps", id, "app.R"))
  }
  yaml::write_yaml(list(
    build = list(type = "r-shiny", runtime_strategy = "system"),
    apps = list(
      list(id = "one", name = "One", path = "./apps/one"),
      list(name = "Two", path = "./apps/two")
    )
  ), file.path(appdir, "_shinytauri.yml"))

  destdir <- file.path(withr::local_tempdir(), "out")
  err <- expect_error(
    export(appdir = appdir, destdir = destdir, build = FALSE, verbose = FALSE)
  )
  expect_match(conditionMessage(err), "entry 2 is missing required id", fixed = TRUE)
  expect_match(conditionMessage(err), "apps: [{ id: 'dashboard', name: 'Dashboard'",
               fixed = TRUE)
})

test_that("export() names a suite entry without a name or a path in readable words", {
  local_no_tauri_lookup()
  appdir <- withr::local_tempdir()
  for (id in c("one", "two")) {
    dir.create(file.path(appdir, "apps", id), recursive = TRUE)
    writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})",
               file.path(appdir, "apps", id, "app.R"))
  }

  for (field in c("name", "path")) {
    second <- list(id = "two", name = "Two", path = "./apps/two")
    second[[field]] <- NULL
    yaml::write_yaml(list(
      build = list(type = "r-shiny", runtime_strategy = "system"),
      apps = list(list(id = "one", name = "One", path = "./apps/one"), second)
    ), file.path(appdir, "_shinytauri.yml"))

    destdir <- file.path(withr::local_tempdir(), "out")
    err <- expect_error(
      export(appdir = appdir, destdir = destdir, build = FALSE, verbose = FALSE)
    )
    expect_match(conditionMessage(err),
                 paste0("entry 2 (\"two\") is missing required ", field), fixed = TRUE)
    expect_match(conditionMessage(err), "apps: [{ id: 'dashboard', name: 'Dashboard'",
                 fixed = TRUE)
    expect_false(dir.exists(destdir))
  }
})

test_that("export() names a suite entry whose id or name is a number in readable words", {
  local_no_tauri_lookup()
  appdir <- withr::local_tempdir()
  for (id in c("one", "two")) {
    dir.create(file.path(appdir, "apps", id), recursive = TRUE)
    writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})",
               file.path(appdir, "apps", id, "app.R"))
  }

  # check_suite_app_ids() stops first, with its own class and hint.
  cases <- list(
    id = c("  - id: 2024", "    name: Two", "    path: ./apps/two"),
    name = c("  - id: two", "    name: 2024", "    path: ./apps/two")
  )
  classes <- c(id = "shinytauri_invalid_app_id", name = "shinytauri_invalid_app_field")
  hints <- c(id = "Put it in quotes", name = "name: '2024'")
  for (field in names(cases)) {
    writeLines(c(
      "build:", "  type: r-shiny", "  runtime_strategy: system", "apps:",
      "  - id: one", "    name: One", "    path: ./apps/one", cases[[field]]
    ), file.path(appdir, "_shinytauri.yml"))

    destdir <- file.path(withr::local_tempdir(), "out")
    err <- expect_error(
      export(appdir = appdir, destdir = destdir, build = FALSE, verbose = FALSE),
      class = classes[[field]]
    )
    msg <- gsub("\\s+", " ", conditionMessage(err))
    expect_match(msg, hints[[field]], fixed = TRUE, label = field)
    expect_false(dir.exists(destdir))
  }
})

test_that("build_multi_app embeds the R runtime once with the unioned package set", {
  skip_if_not_installed("mockery")
  local_host("mac")
  local_suite_build_ok()
  local_no_cached_runtime()

  apps_dir <- withr::local_tempdir()
  output_dir <- file.path(withr::local_tempdir(), "tauri-app")

  config <- list(
    build = list(type = "r-shiny", runtime_strategy = "bundled"),
    apps = list(
      list(id = "dash",   name = "Dash",   path = "./apps/dash"),
      list(id = "report", name = "Report", path = "./apps/report")
    )
  )
  apps_manifest <- list(
    list(id = "dash", name = "Dash", path = "src/apps/dash",
         type = "r-shiny", runtime_strategy = "bundled"),
    list(id = "report", name = "Report", path = "src/apps/report",
         type = "r-shiny", runtime_strategy = "bundled")
  )

  # Direct union of each app's packages, deliberately unsorted with a duplicate.
  union_pkgs <- c("shiny", "bslib", "shiny", "DT")

  embed_rec <- mockery::mock()
  mockery::stub(build_multi_app, "embed_r_runtime",
    function(output_dir, packages, repos, version, platform, arch, verbose = TRUE,
             prune, local_packages) {
      embed_rec(packages = packages, prune = prune, local_packages = local_packages)
      invisible(TRUE)
    })
  mockery::stub(build_multi_app, "process_templates", function(...) invisible(TRUE))
  mockery::stub(build_multi_app, "build_for_platforms", function(...) invisible(TRUE))
  mockery::stub(build_multi_app, "validate_build_output", function(...) invisible(TRUE))

  build_multi_app(
    apps_dir = apps_dir, output_dir = output_dir, app_name = "Suite",
    apps_manifest = apps_manifest, default_type = "r-shiny",
    runtime_strategy = "bundled", sign = FALSE,
    platform = "mac", arch = "arm64", icon = NULL, config = config,
    overwrite = TRUE, verbose = FALSE,
    r_packages = union_pkgs
  )

  expect_equal(length(mockery::mock_calls(embed_rec)), 1)
  embed_args <- mockery::mock_args(embed_rec)[[1]]
  expect_equal(embed_args$packages, sort(unique(union_pkgs)))
  expect_true(embed_args$prune)   # dependencies.r.prune defaults to TRUE
  expect_equal(embed_args$local_packages, character(0))   # no dependencies.r.local_packages
})

test_that("build_multi_app passes dependencies.r.prune from config to embed_r_runtime", {
  skip_if_not_installed("mockery")
  local_host("mac")
  local_suite_build_ok()
  local_no_cached_runtime()

  apps_dir <- withr::local_tempdir()
  output_dir <- file.path(withr::local_tempdir(), "tauri-app")

  config <- list(
    build = list(type = "r-shiny", runtime_strategy = "bundled"),
    dependencies = list(r = list(prune = FALSE)),
    apps = list(
      list(id = "dash",   name = "Dash",   path = "./apps/dash"),
      list(id = "report", name = "Report", path = "./apps/report")
    )
  )
  apps_manifest <- list(
    list(id = "dash", name = "Dash", path = "src/apps/dash",
         type = "r-shiny", runtime_strategy = "bundled"),
    list(id = "report", name = "Report", path = "src/apps/report",
         type = "r-shiny", runtime_strategy = "bundled")
  )

  embed_rec <- mockery::mock()
  mockery::stub(build_multi_app, "embed_r_runtime",
    function(output_dir, packages, repos, version, platform, arch, verbose = TRUE,
             prune, local_packages) {
      embed_rec(prune = prune, local_packages = local_packages)
      invisible(TRUE)
    })
  mockery::stub(build_multi_app, "process_templates", function(...) invisible(TRUE))
  mockery::stub(build_multi_app, "build_for_platforms", function(...) invisible(TRUE))
  mockery::stub(build_multi_app, "validate_build_output", function(...) invisible(TRUE))

  build_multi_app(
    apps_dir = apps_dir, output_dir = output_dir, app_name = "Suite",
    apps_manifest = apps_manifest, default_type = "r-shiny",
    runtime_strategy = "bundled", sign = FALSE,
    platform = "mac", arch = "arm64", icon = NULL, config = config,
    overwrite = TRUE, verbose = FALSE,
    r_packages = "shiny"
  )

  expect_false(mockery::mock_args(embed_rec)[[1]]$prune)
  expect_equal(mockery::mock_args(embed_rec)[[1]]$local_packages, character(0))

  # A quoted "false" in a config built in R also turns pruning off, with a
  # single warning from the up-front check.
  config$dependencies$r$prune <- "false"
  quoted_rec <- mockery::mock()
  withCallingHandlers(
    build_multi_app(
      apps_dir = apps_dir, output_dir = output_dir, app_name = "Suite",
      apps_manifest = apps_manifest, default_type = "r-shiny",
      runtime_strategy = "bundled", sign = FALSE,
      platform = "mac", arch = "arm64", icon = NULL, config = config,
      overwrite = TRUE, verbose = FALSE,
      r_packages = "shiny"
    ),
    shinytauri_quoted_flag = function(w) {
      quoted_rec()
      invokeRestart("muffleWarning")
    }
  )
  expect_equal(length(mockery::mock_calls(quoted_rec)), 1L)
  # Second build, so the second embed_r_runtime() call.
  expect_false(mockery::mock_args(embed_rec)[[2]]$prune)
})

test_that("build_multi_app rejects a bad dependencies.r.prune before creating or downloading anything", {
  apps_dir <- withr::local_tempdir()
  dir.create(file.path(apps_dir, "dash"))
  writeLines("library(shiny)", file.path(apps_dir, "dash", "app.R"))
  output_dir <- file.path(withr::local_tempdir(), "tauri-app")

  config <- list(
    build = list(type = "r-shiny", runtime_strategy = "bundled"),
    dependencies = list(r = list(prune = "maybe")),
    apps = list(
      list(id = "dash",   name = "Dash",   path = "./apps/dash"),
      list(id = "report", name = "Report", path = "./apps/report")
    )
  )
  apps_manifest <- list(
    list(id = "dash", name = "Dash", path = "src/apps/dash",
         type = "r-shiny", runtime_strategy = "bundled"),
    list(id = "report", name = "Report", path = "src/apps/report",
         type = "r-shiny", runtime_strategy = "bundled")
  )

  # The real embed_r_runtime() runs; record whether it gets as far as
  # downloading or copying a runtime.
  calls_rec <- mockery::mock()
  record <- function(name, value = NULL) {
    force(value)
    function(...) {
      calls_rec(name)
      value
    }
  }
  local_mocked_bindings(
    resolve_runtime_version = function(...) "4.6.1",
    install_r_portable = record("install_r_portable", file.path(apps_dir, "cached-r")),
    copy_dir_contents = record("copy_dir_contents")
  )

  expect_error(
    build_multi_app(
      apps_dir = apps_dir, output_dir = output_dir, app_name = "Suite",
      apps_manifest = apps_manifest, default_type = "r-shiny",
      runtime_strategy = "bundled", sign = FALSE,
      platform = "mac", arch = "arm64", icon = NULL, config = config,
      overwrite = TRUE, verbose = FALSE,
      r_packages = "shiny"
    ),
    "dependencies.r.prune",
    class = "shinytauri_invalid_flag"
  )
  calls <- vapply(mockery::mock_args(calls_rec), `[[`, character(1), 1)
  expect_equal(calls, character(0))
  expect_false(dir.exists(output_dir))
})

test_that("build_multi_app passes the target platforms to process_templates", {
  skip_if_not_installed("mockery")
  local_suite_build_ok()
  # Two systems pass neither the host check nor rust_target_triple().
  local_mocked_bindings(
    check_tauri_build_host = function(...) invisible(NULL),
    rust_target_triple = function(platform, arch) "aarch64-apple-darwin"
  )

  templates_rec <- mockery::mock()
  local_mocked_bindings(
    process_templates = templates_rec,
    build_for_platforms = function(...) invisible(TRUE),
    validate_build_output = function(...) invisible(TRUE)
  )
  config <- list(
    build = list(type = "r-shiny", runtime_strategy = "system"),
    apps = list(
      list(id = "dash",   name = "Dash",   path = "./apps/dash"),
      list(id = "report", name = "Report", path = "./apps/report")
    )
  )

  build_multi_app(
    apps_dir = withr::local_tempdir(),
    output_dir = file.path(withr::local_tempdir(), "tauri-app"),
    app_name = "Suite", apps_manifest = list(), default_type = "r-shiny",
    runtime_strategy = "system", sign = FALSE,
    platform = c("mac", "win"), arch = "arm64", icon = NULL, config = config,
    overwrite = TRUE, verbose = FALSE
  )

  mockery::expect_called(templates_rec, 1)
  expect_equal(mockery::mock_args(templates_rec)[[1]]$platform, c("mac", "win"))
})

test_that("build_multi_app writes runtime-manifest.json into each auto-download app dir", {
  local_no_r_lookup()
  local_mocked_bindings(fetch_published_sha256 = function(...) strrep("a", 64))
  skip_if_not_installed("mockery")
  local_host("mac")
  local_suite_build_ok()

  apps_dir <- withr::local_tempdir()
  dir.create(file.path(apps_dir, "dash"))
  dir.create(file.path(apps_dir, "report"))
  writeLines("library(shiny)", file.path(apps_dir, "dash", "app.R"))
  writeLines("library(shiny)", file.path(apps_dir, "report", "app.R"))

  output_dir <- file.path(withr::local_tempdir(), "tauri-app")

  config <- list(
    build = list(type = "r-shiny", runtime_strategy = "auto-download"),
    apps = list(
      list(id = "dash",   name = "Dash",   path = "./apps/dash"),
      list(id = "report", name = "Report", path = "./apps/report")
    )
  )
  apps_manifest <- list(
    list(id = "dash", name = "Dash", path = "src/apps/dash",
         type = "r-shiny", runtime_strategy = "auto-download"),
    list(id = "report", name = "Report", path = "src/apps/report",
         type = "r-shiny", runtime_strategy = "auto-download")
  )

  mockery::stub(build_multi_app, "process_templates", function(...) invisible(TRUE))
  mockery::stub(build_multi_app, "build_for_platforms", function(...) invisible(TRUE))
  mockery::stub(build_multi_app, "validate_build_output", function(...) invisible(TRUE))

  build_multi_app(
    apps_dir = apps_dir, output_dir = output_dir, app_name = "Suite",
    apps_manifest = apps_manifest, default_type = "r-shiny",
    runtime_strategy = "auto-download", sign = FALSE,
    platform = "mac", arch = "arm64", icon = NULL, config = config,
    overwrite = TRUE, verbose = FALSE
  )

  expect_true(fs::file_exists(
    fs::path(output_dir, "resources", "apps", "dash", "runtime-manifest.json")))
  expect_true(fs::file_exists(
    fs::path(output_dir, "resources", "apps", "report", "runtime-manifest.json")))
})

test_that("build_multi_app passes the signing credentials to build_for_platforms", {
  tools <- local_fake_apple_tools()
  before <- tools$search()
  local_host("mac")
  local_signing_env(CSC_LINK = fake_certificate())
  local_suite_build_ok()
  apps_dir <- withr::local_tempdir()
  output_dir <- file.path(withr::local_tempdir(), "tauri-app")

  config <- list(
    build = list(type = "r-shiny"),
    signing = list(sign = TRUE, mac = list(team_id = "TEAM123456")),
    apps = list(
      list(id = "dash",   name = "Dash",   path = "./apps/dash"),
      list(id = "report", name = "Report", path = "./apps/report")
    )
  )
  apps_manifest <- list(
    list(id = "dash", name = "Dash", path = "src/apps/dash",
         type = "r-shiny", runtime_strategy = "shinylive"),
    list(id = "report", name = "Report", path = "src/apps/report",
         type = "r-shiny", runtime_strategy = "shinylive")
  )

  build_rec <- mockery::mock(invisible(TRUE))
  local_mocked_bindings(
    process_templates = function(...) invisible(TRUE),
    build_for_platforms = build_rec,
    validate_build_output = function(...) invisible(TRUE)
  )

  build_multi_app(
    apps_dir = apps_dir, output_dir = output_dir, app_name = "Suite",
    apps_manifest = apps_manifest, default_type = "r-shiny",
    runtime_strategy = "shinylive", sign = TRUE,
    platform = "mac", arch = "arm64", icon = NULL, config = config,
    overwrite = TRUE, verbose = FALSE
  )

  mockery::expect_called(build_rec, 1)
  build_args <- mockery::mock_args(build_rec)[[1]]
  expect_equal(build_args$signing$identity$name, FAKE_IDENTITY)
  expect_equal(build_args$config$signing$mac$team_id, "TEAM123456")
  # The temporary keychain is gone when the build ends.
  expect_false(file.exists(build_args$signing$keychain))
  expect_equal(tools$search(), before)
})

test_that("export_multi_app stages one shared shinylive site and build copies it once", {
  local_no_tauri_lookup()
  skip_if_not_installed("mockery")
  local_suite_build_ok()

  appdir <- withr::local_tempdir()
  dir.create(file.path(appdir, "apps", "alpha"), recursive = TRUE)
  dir.create(file.path(appdir, "apps", "beta"), recursive = TRUE)
  writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})",
             file.path(appdir, "apps", "alpha", "app.R"))
  writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})",
             file.path(appdir, "apps", "beta", "app.R"))

  yaml::write_yaml(list(
    app = list(name = "Suite", version = "1.0.0"),
    build = list(type = "r-shiny", runtime_strategy = "shinylive"),
    apps = list(
      list(id = "alpha", name = "Alpha", path = "./apps/alpha"),
      list(id = "beta",  name = "Beta",  path = "./apps/beta")
    )
  ), file.path(appdir, "_shinytauri.yml"))

  config  <- read_config(appdir)
  destdir <- withr::local_tempdir()

  # Fake the converter: write the per-app subdir entry plus a SHARED, additive
  # shinylive/ asset tree at the site root (the subdir export model).
  fake_convert <- function(appdir, output_dir, subdir = NULL,
                           overwrite = FALSE, verbose = TRUE) {
    fs::dir_create(output_dir, recurse = TRUE)
    fs::dir_create(fs::path(output_dir, "shinylive"), recurse = TRUE)
    writeLines("asset", fs::path(output_dir, "shinylive", "webr.js"))
    fs::dir_create(fs::path(output_dir, subdir), recurse = TRUE)
    writeLines("<html></html>", fs::path(output_dir, subdir, "index.html"))
    fs::path_abs(output_dir)
  }

  testthat::local_mocked_bindings(
    convert_shiny_to_shinylive = fake_convert,
    process_templates        = function(...) invisible(TRUE),
    build_for_platforms      = function(...) invisible(TRUE),
    validate_build_output    = function(...) invisible(TRUE)
  )

  result <- export_multi_app(
    appdir = appdir, destdir = destdir, config = config,
    app_name = "Suite", overwrite = TRUE, build = TRUE, verbose = FALSE
  )
  out <- result$tauri_app

  # Exactly one shared asset tree + two app subdirs under the shared site.
  expect_true(fs::dir_exists(fs::path(out, "resources", "shinylive-site", "shinylive")))
  expect_true(fs::dir_exists(fs::path(out, "resources", "shinylive-site", "alpha")))
  expect_true(fs::dir_exists(fs::path(out, "resources", "shinylive-site", "beta")))
  expect_true(fs::file_exists(fs::path(out, "resources", "shinylive-site", "alpha", "index.html")))

  # No per-app shinylive copies leaked into resources/apps/<id> (Defect 2 stays fixed).
  expect_false(fs::dir_exists(fs::path(out, "resources", "apps", "alpha")))
  expect_false(fs::dir_exists(fs::path(out, "resources", "apps", "beta")))

  # Serve descriptors, order preserved, no stray top-level path.
  expect_equal(result$apps[[1]]$serve$kind, "shinylive")
  expect_equal(result$apps[[1]]$serve$site, "src/shinylive-site")
  expect_equal(result$apps[[1]]$serve$subdir, "alpha")
  expect_equal(result$apps[[2]]$serve$subdir, "beta")
  expect_null(result$apps[[1]]$path)
})

# --- Bundled-union scoping bug (container packages must not reach embed_r_runtime) ---

test_that("export_multi_app does not include container-app packages in bundled embed", {
  local_no_tauri_lookup()
  local_no_r_lookup()
  local_mocked_bindings(validate_container_available = function(...) "docker")
  local_host("mac")
  local_suite_build_ok()
  local_no_cached_runtime()
  # Fixture: two R apps -- one bundled, one container. The bundled app declares
  # pkgA; the container app declares pkgB. After the fix, embed_r_runtime must
  # receive only pkgA.  Before the fix it received both, because the union
  # accumulation was gated on app TYPE not app STRATEGY.

  appdir <- withr::local_tempdir()
  dir.create(file.path(appdir, "apps", "rbundled"), recursive = TRUE)
  dir.create(file.path(appdir, "apps", "rcontainer"), recursive = TRUE)
  writeLines(
    "library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})",
    file.path(appdir, "apps", "rbundled", "app.R")
  )
  writeLines(
    "library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})",
    file.path(appdir, "apps", "rcontainer", "app.R")
  )

  config <- list(
    app  = list(name = "Suite", version = "1.0.0"),
    build = list(type = "r-shiny", runtime_strategy = "bundled"),
    apps = list(
      list(id = "rbundled",   name = "Bundled App",   path = "./apps/rbundled"),
      list(id = "rcontainer", name = "Container App", path = "./apps/rcontainer",
           runtime_strategy = "container")
    )
  )

  destdir <- withr::local_tempdir()
  embed_rec <- mockery::mock()

  local_mocked_bindings(
    # Controlled dependency resolution: bundled app gets pkgA, container gets pkgB.
    resolve_app_dependencies = function(appdir, app_type, runtime_strategy, config, ...) {
      if (identical(runtime_strategy, "bundled")) {
        list(language = "r", packages = c("pkgA"), repos = list())
      } else {
        list(language = "r", packages = c("pkgB"), repos = list())
      }
    },
    # Avoid network calls inside generate_dependency_manifest (query_sysreqs).
    generate_dependency_manifest = function(packages, language,
                                            repos = NULL, index_urls = NULL,
                                            local_packages = character(0),
                                            requirements = NULL,
                                            bioconductor = NULL) {
      '{"schema_version":"2","language":"r","packages":[]}'
    },
    # Capture what embed_r_runtime receives.
    embed_r_runtime = function(output_dir, packages, repos, version,
                               platform, arch, verbose = TRUE,
                               prune, local_packages) {
      embed_rec(packages = packages, prune = prune, local_packages = local_packages)
      invisible(TRUE)
    },
    # Stub the heavy build-pipeline steps.
    process_templates        = function(...) invisible(TRUE),
    build_for_platforms      = function(...) invisible(TRUE),
    validate_build_output    = function(...) invisible(TRUE)
  )

  export_multi_app(
    appdir   = appdir,
    destdir  = destdir,
    config   = config,
    app_name = "Suite",
    platform = "mac",
    arch     = "arm64",
    build    = TRUE,
    overwrite = TRUE,
    verbose  = FALSE
  )

  embed_args <- mockery::mock_args(embed_rec)[[1]]
  expect_true("pkgA" %in% embed_args$packages,
    label = "bundled app's package (pkgA) must reach embed_r_runtime")
  expect_false("pkgB" %in% embed_args$packages,
    label = "container app's package (pkgB) must NOT reach embed_r_runtime")
  expect_true(embed_args$prune)   # dependencies.r.prune defaults to TRUE
  expect_equal(embed_args$local_packages, character(0))   # no dependencies.r.local_packages
})

# --- build_multi_app(): the front steps and the shared tail ---

# Two system apps staged as export_multi_app() stages them, and the
# build_multi_app() arguments that build them for macOS.
local_system_suite <- function(env = parent.frame()) {
  apps_dir <- withr::local_tempdir(.local_envir = env)
  for (id in c("dash", "admin")) {
    fs::dir_create(fs::path(apps_dir, id))
    writeLines("library(shiny)\nshinyApp(fluidPage(), function(input, output) {})",
               fs::path(apps_dir, id, "app.R"))
  }
  config <- list(
    build = list(type = "r-shiny", runtime_strategy = "system"),
    apps = list(list(id = "dash", name = "Dash", path = "./apps/dash"),
                list(id = "admin", name = "Admin", path = "./apps/admin"))
  )
  apps_manifest <- lapply(config$apps, function(app) {
    list(id = app$id, name = app$name, type = "r-shiny", runtime_strategy = "system",
         serve = list(kind = "native", path = paste0("src/apps/", app$id),
                      runtime_strategy = "system"))
  })
  list(
    apps_dir = apps_dir,
    output_dir = fs::path(withr::local_tempdir(.local_envir = env), "tauri-app"),
    app_name = "Suite", apps_manifest = apps_manifest, default_type = "r-shiny",
    runtime_strategy = "system", sign = FALSE, platform = "mac", arch = "arm64",
    icon = NULL, config = config, overwrite = FALSE, verbose = FALSE
  )
}

test_that("build_multi_app checks the toolchain before it copies anything", {
  local_host("mac")
  local_mocked_bindings(
    validate_rust_toolchain = function(...) cli::cli_abort("no rust", class = "test_no_rust")
  )
  args <- local_system_suite()

  expect_error(do.call(build_multi_app, args), class = "test_no_rust")
  expect_false(dir.exists(fs::path(args$output_dir, "resources", "apps")))
})

test_that("build_multi_app checks the build host before the triples", {
  local_host("mac")
  local_suite_build_ok()
  args <- local_system_suite()
  args$platform <- "win"

  err <- expect_error(do.call(build_multi_app, args), class = "shinytauri_cross_build")
  expect_false(inherits(err, "shinytauri_unsupported_target"))
  expect_false(dir.exists(fs::path(args$output_dir, "resources", "apps")))
})

test_that("build_multi_app refuses an existing folder without overwrite", {
  local_host("mac")
  local_suite_build_ok()
  args <- local_system_suite()
  fs::dir_create(args$output_dir)
  writeLines("previous build", fs::path(args$output_dir, "keep.txt"))

  expect_error(do.call(build_multi_app, args), class = "shinytauri_output_exists")
  expect_true(file.exists(fs::path(args$output_dir, "keep.txt")))
})

test_that("a suite builds through the shared tail", {
  local_fake_tauri_build()
  args <- local_system_suite()

  do.call(build_multi_app, args)

  expect_setequal(list.files(fs::path(args$output_dir, "dist")),
                  c("Suite.app", "Suite_1.0.0_aarch64.dmg"))
})

test_that("a suite builds the formats of build.formats too", {
  local_fake_tauri_build(platform = "linux", arch = "x64")
  args <- local_system_suite()
  args$platform <- "linux"
  args$arch <- "x64"
  args$config$build$formats <- c("rpm", "msi")

  do.call(build_multi_app, args)

  expect_setequal(list.files(fs::path(args$output_dir, "dist")),
                  c("Suite_1.0.0_amd64.AppImage", "Suite-1.0.0-1.x86_64.rpm"))
})

# --- The project layout ---

# Write a suite under `root`: each app in `apps` gets a folder at its `path`
# holding a minimal app.R, or app.py for a "py-shiny" app, and the lines of
# its `requirements`, if any, as requirements.txt. Returns the config
# export_multi_app() takes, with the suite default `type` and `strategy`.
write_layout_suite <- function(root, apps, strategy = "system", type = "r-shiny") {
  for (app in apps) {
    dir <- fs::path(root, app$path)
    fs::dir_create(dir)
    if (identical(app$type %||% type, "py-shiny")) {
      writeLines("from shiny import App, ui\napp = App(ui.page_fluid(), None)",
                 fs::path(dir, "app.py"))
    } else {
      writeLines("library(shiny)\nshinyApp(fluidPage(), function(input, output) {})",
                 fs::path(dir, "app.R"))
    }
    if (!is.null(app$requirements)) {
      writeLines(app$requirements, fs::path(dir, "requirements.txt"))
    }
  }
  list(
    app = list(name = "Suite", version = "1.0.0"),
    build = list(type = type, runtime_strategy = strategy),
    apps = lapply(apps, function(app) {
      app$requirements <- NULL
      app
    })
  )
}

# The suite of these tests: `live`, a shinylive app, and `dash`, an R app at
# `dash_path` with the suite's default strategy.
live_dash_apps <- function(dash_path = "./apps/dash") {
  list(
    list(id = "live", name = "Live", path = "./apps/live",
         runtime_strategy = "shinylive"),
    list(id = "dash", name = "Dash", path = dash_path)
  )
}

# Build suites with the fake Tauri build, the shinylive converter faked as in
# the shared-site test above, and no lookups of R, the repositories or system
# requirements.
local_layout_build <- function(env = parent.frame()) {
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
}

# Export and build the suite; returns the project folder.
build_layout_suite <- function(appdir, config, destdir = NULL) {
  destdir <- destdir %||% file.path(withr::local_tempdir(.local_envir = parent.frame()), "out")
  result <- export_multi_app(appdir, destdir, config, overwrite = TRUE,
                             verbose = FALSE)
  result$tauri_app
}

test_that("a suite build puts its files in design 6.3's tree", {
  skip_if_not_installed("renv")
  local_layout_build()
  appdir <- withr::local_tempdir()
  config <- write_layout_suite(appdir, live_dash_apps())
  destdir <- file.path(withr::local_tempdir(), "out")

  project <- build_layout_suite(appdir, config, destdir)

  resources <- fs::path(project, "resources")
  manifest_path <- fs::path(resources, "apps-manifest.json")
  manifest <- jsonlite::fromJSON(manifest_path, simplifyVector = FALSE)
  expect_equal(names(manifest),
               c("schema_version", "apps", "default_type", "runtime_strategy"))
  expect_true(fs::file_exists(fs::path(resources, "apps", "dash", "app.R")))
  expect_true(fs::file_exists(fs::path(resources, "apps", "dash", "dependencies.json")))
  expect_true(fs::file_exists(fs::path(resources, "shinylive-site", "live", "index.html")))
  expect_true(fs::dir_exists(fs::path(resources, "shinylive-site", "shinylive")))
  # The serve values keep shinyelectron's src/.
  expect_equal(manifest$apps[[1]]$serve$site, "src/shinylive-site")
  expect_equal(manifest$apps[[2]]$serve$path, "src/apps/dash")
  expect_false(file.exists(fs::path(project, "src")))
  expect_false(file.exists(fs::path(project, "apps-manifest.json")))
  staged <- fs::path(destdir, "apps-manifest.json")
  expect_identical(readBin(manifest_path, "raw", file.size(manifest_path)),
                   readBin(staged, "raw", file.size(staged)))
})

test_that("bundled runtimes go into resources/runtime", {
  skip_if_not_installed("renv")
  local_layout_build()
  rec <- new.env()
  local_mocked_bindings(
    embed_r_runtime = function(output_dir, packages, repos, version, platform,
                               arch, verbose = TRUE, prune = TRUE,
                               local_packages = character(0)) {
      rec$r <- output_dir
      invisible(fs::path(output_dir, "runtime", "R"))
    },
    embed_python_runtime = function(output_dir, packages, index_urls, version,
                                    platform, arch, verbose = TRUE) {
      rec$python <- output_dir
      invisible(fs::path(output_dir, "runtime", "Python"))
    },
    check_runtime_links = function(...) invisible(TRUE)
  )
  appdir <- withr::local_tempdir()
  config <- write_layout_suite(appdir, list(
    list(id = "dash", name = "Dash", path = "./apps/dash"),
    list(id = "py", name = "Py", path = "./apps/py", type = "py-shiny",
         requirements = "shiny")
  ), strategy = "bundled")

  project <- build_layout_suite(appdir, config)

  expect_same_path(rec$r, fs::path(project, "resources"))
  expect_same_path(rec$python, fs::path(project, "resources"))
})

test_that("a suite whose pip install fails stops the build", {
  local_layout_build()
  local_mocked_bindings(
    embed_python_runtime = function(output_dir, packages, index_urls, version,
                                    platform, arch, verbose = TRUE) {
      cli::cli_warn(c("Failed to install some Python packages",
                      "x" = "ERROR: No matching distribution found for nopkg"))
      invisible(fs::path(output_dir, "runtime", "Python"))
    }
  )
  appdir <- withr::local_tempdir()
  config <- write_layout_suite(appdir, list(
    list(id = "one", name = "One", path = "./apps/one"),
    list(id = "two", name = "Two", path = "./apps/two")
  ), strategy = "bundled", type = "py-shiny")
  # The suite's Python apps share the requirements at its root.
  writeLines("nopkg", fs::path(appdir, "requirements.txt"))

  err <- expect_error(build_layout_suite(appdir, config),
                      class = "shinytauri_python_packages_failed")
  expect_match(conditionMessage(err), "No matching distribution found for nopkg",
               fixed = TRUE)
})

test_that("auto-download apps get their runtime manifest in their own folder", {
  skip_if_not_installed("renv")
  local_layout_build()
  rec <- new.env()
  rec$dirs <- character(0)
  local_mocked_bindings(
    write_runtime_manifest = function(app_dir, ...) {
      rec$dirs <- c(rec$dirs, as.character(app_dir))
      invisible(NULL)
    }
  )
  appdir <- withr::local_tempdir()
  config <- write_layout_suite(appdir, live_dash_apps(), strategy = "auto-download")

  project <- build_layout_suite(appdir, config)

  expect_length(rec$dirs, 1)
  expect_same_path(rec$dirs, fs::path(project, "resources", "apps", "dash"))
})

test_that("a suite looks up each language's checksum once, and warns once when there is none", {
  skip_if_not_installed("renv")
  local_layout_build()
  rec <- new.env()
  rec$urls <- character(0)
  local_mocked_bindings(fetch_published_sha256 = function(checksum_url, ...) {
    rec$urls <- c(rec$urls, checksum_url)
    NULL
  })
  apps <- list(
    list(id = "r1", name = "R 1", path = "./apps/r1"),
    list(id = "r2", name = "R 2", path = "./apps/r2"),
    list(id = "py1", name = "Py 1", path = "./apps/py1", type = "py-shiny", requirements = "shiny"),
    list(id = "py2", name = "Py 2", path = "./apps/py2", type = "py-shiny", requirements = "shiny")
  )
  appdir <- withr::local_tempdir()
  config <- write_layout_suite(appdir, apps, strategy = "auto-download")

  warned <- capture_warnings(project <- build_layout_suite(appdir, config))

  expect_length(warned, 2)
  expect_match(warned[[1]], "download R without checking it", fixed = TRUE)
  expect_match(warned[[2]], "download Python without checking it", fixed = TRUE)
  expect_length(rec$urls, 2)
  manifest <- function(id) {
    readLines(fs::path(project, "resources", "apps", id, "runtime-manifest.json"))
  }
  expect_identical(manifest("r1"), manifest("r2"))
  expect_identical(manifest("py1"), manifest("py2"))
  expect_match(paste(manifest("r1"), collapse = ""), '"language": "r"', fixed = TRUE)
  expect_match(paste(manifest("py1"), collapse = ""), '"language": "python"', fixed = TRUE)
})

test_that("a dead link in a bundled suite stops the build", {
  skip_on_os("windows")
  skip_if_not_installed("renv")
  local_layout_build()
  local_mocked_bindings(
    embed_r_runtime = function(output_dir, ...) {
      runtime <- fs::path(output_dir, "runtime", "R")
      fs::dir_create(runtime)
      fs::link_create(fs::path(runtime, "missing"), fs::path(runtime, "dead"))
      invisible(runtime)
    }
  )
  appdir <- withr::local_tempdir()
  config <- write_layout_suite(appdir, live_dash_apps(), strategy = "bundled")

  expect_error(build_layout_suite(appdir, config),
               class = "shinytauri_resource_symlink")
})

test_that("a suite under a folder with spaces and accents builds", {
  skip_if_not_installed("renv")
  local_layout_build()
  appdir <- file.path(withr::local_tempdir(), "Zoë's suite")
  config <- write_layout_suite(appdir, live_dash_apps("./apps/My Dash"))
  writeLines('color:\n  primary: "#111111"', fs::path(appdir, "_brand.yml"))

  project <- build_layout_suite(appdir, config)

  expect_true(fs::file_exists(fs::path(project, "resources", "apps", "dash", "app.R")))
  expect_true("Suite.app" %in% list.files(fs::path(project, "dist")))
  # The build reads the brand at the suite root.
  launcher <- readLines(fs::path(project, "ui", "launcher.html"), encoding = "UTF-8")
  expect_true(any(grepl("--se-primary: #111111;", launcher, fixed = TRUE)))
})

# --- A suite's pages, settings, icons and brand ---

test_that("process_templates writes a suite's pages and settings", {
  d <- withr::local_tempdir()
  apps <- list(
    list(id = "app1", name = "App One", description = "First app",
         path = "src/apps/app1", type = "r-shiny"),
    list(id = "app2", name = "App Two", description = "Second app",
         path = "src/apps/app2", type = "py-shiny")
  )

  process_templates(d, "Multi Suite", "r-shiny", runtime_strategy = "system",
                    config = list(app = list(version = "1.0.0")),
                    is_multi_app = TRUE, apps_manifest = apps,
                    verbose = FALSE)

  launcher <- readLines(file.path(d, "ui", "launcher.html"), encoding = "UTF-8")
  expect_true(any(grepl("App One", launcher, fixed = TRUE)))
  expect_true(any(grepl("App Two", launcher, fixed = TRUE)))
  expect_true(file.exists(file.path(d, "ui", "lifecycle.html")))
  expect_true(file.exists(file.path(d, "ui", "bridge.js")))
  settings <- jsonlite::read_json(file.path(d, "resources", "shinytauri.json"))
  expect_equal(settings$app_name, "Multi Suite")
  expect_equal(settings$backend, "native-r")
  expect_equal(settings$backend_config$runtime_strategy, "system")
})

test_that("process_templates() leaves a suite's Dockerfile to build_multi_app()", {
  local_no_r_lookup()
  d <- withr::local_tempdir()
  apps <- list(
    list(id = "app1", name = "App One", type = "r-shiny"),
    list(id = "app2", name = "App Two", type = "py-shiny")
  )

  process_templates(d, "Multi Suite", "r-shiny", runtime_strategy = "container",
                    config = list(app = list(version = "1.0.0")),
                    is_multi_app = TRUE, apps_manifest = apps,
                    verbose = FALSE)

  expect_true(file.exists(file.path(d, "resources", "shinytauri.json")))
  expect_false(file.exists(file.path(d, "resources", "dockerfiles")))
})

test_that("launcher icons go to ui/assets/apps", {
  skip_if_not_installed("renv")
  local_layout_build()
  appdir <- withr::local_tempdir()
  config <- write_layout_suite(appdir, list(
    list(id = "dash", name = "Dash", path = "./apps/dash", icon = "dash.png"),
    list(id = "admin", name = "Admin", path = "./apps/admin")
  ))
  writeBin(as.raw(1:16), fs::path(appdir, "dash.png"))

  project <- build_layout_suite(appdir, config)

  icon <- fs::path(project, "ui", "assets", "apps", "dash.png")
  expect_identical(readBin(icon, "raw", 100), as.raw(1:16))
  expect_false(file.exists(fs::path(project, "resources", "assets", "apps")))
  manifest <- jsonlite::read_json(fs::path(project, "resources", "apps-manifest.json"))
  expect_equal(manifest$apps[[1]]$icon, "assets/apps/dash.png")
  expect_null(manifest$apps[[2]]$icon)
})

# A suite root whose first app is ./apps/one, a path relative to the root.
# `root_brand` and `app_brand` are the lines of the root's and the first
# app's _brand.yml; NULL writes none. Returns the suite's config.
write_brand_suite <- function(root, root_brand = NULL, app_brand = NULL) {
  first_app <- fs::path(root, "apps", "one")
  fs::dir_create(first_app)
  if (!is.null(root_brand)) writeLines(root_brand, fs::path(root, "_brand.yml"))
  if (!is.null(app_brand)) writeLines(app_brand, fs::path(first_app, "_brand.yml"))
  list(
    app = list(version = "1.0.0"),
    apps = list(list(id = "one", name = "One", path = "./apps/one"),
                list(id = "two", name = "Two", path = "./apps/two"))
  )
}

# Write the suite's pages with process_templates() and return its launcher
# page as one string.
suite_launcher_page <- function(config, suite_root) {
  out <- withr::local_tempdir()
  process_templates(out, "Suite", "r-shiny", runtime_strategy = "system",
                    config = config, is_multi_app = TRUE,
                    apps_manifest = config$apps, suite_root = suite_root,
                    verbose = FALSE)
  paste(readLines(fs::path(out, "ui", "launcher.html"), encoding = "UTF-8"),
        collapse = "\n")
}

test_that("a suite brand comes from the suite root first", {
  root <- file.path(withr::local_tempdir(), "Zoë's suite")
  config <- write_brand_suite(root,
                              root_brand = 'color:\n  primary: "#111111"',
                              app_brand = 'color:\n  primary: "#222222"')

  expect_match(suite_launcher_page(config, root),
               "--se-primary: #111111;", fixed = TRUE)

  fs::file_delete(fs::path(root, "_brand.yml"))
  expect_match(suite_launcher_page(config, root),
               "--se-primary: #222222;", fixed = TRUE)

  fs::file_delete(fs::path(root, "apps", "one", "_brand.yml"))
  expect_match(suite_launcher_page(config, root),
               "--se-primary: #2563eb;", fixed = TRUE)
})

test_that("a broken suite brand warns and falls back to the first app's", {
  root <- file.path(withr::local_tempdir(), "suite")
  config <- write_brand_suite(root, root_brand = "color: [",
                              app_brand = 'color:\n  primary: "#222222"')

  expect_warning(page <- suite_launcher_page(config, root), "Failed to parse")
  expect_match(page, "--se-primary: #222222;", fixed = TRUE)
})

test_that("a suite brand's palette references resolve", {
  root <- file.path(withr::local_tempdir(), "suite")
  config <- write_brand_suite(
    root,
    root_brand = 'color:\n  palette:\n    plum: "#8e4585"\n  primary: plum'
  )

  expect_match(suite_launcher_page(config, root),
               "--se-primary: #8e4585;", fixed = TRUE)
})

# --- Container apps in a suite ---

# A suite of `dash`, a system R app, and `box`, an R app with the container
# strategy, built with local_layout_build() and no engine check. The
# suite's default strategy is not container, so the container settings reach
# `box` only through the rule for mixed suites. `container` is the suite's container
# settings, `root` the suite root and `extra` more app entries after `box`.
# Returns the suite root and its config.
local_container_suite <- function(container = NULL,
                                  root = withr::local_tempdir(.local_envir = env),
                                  extra = list(), env = parent.frame()) {
  local_layout_build(env = env)
  testthat::local_mocked_bindings(
    validate_container_available = function(...) "docker",
    .env = env
  )
  config <- write_layout_suite(root, c(list(
    list(id = "dash", name = "Dash", path = "./apps/dash"),
    list(id = "box", name = "Box", path = "./apps/box",
         runtime_strategy = "container")
  ), extra))
  config$container <- container
  list(appdir = root, config = config)
}

test_that("a container suite without container.image writes the suite Dockerfile", {
  skip_if_not_installed("renv")
  s <- local_container_suite(
    extra = list(list(id = "crate", name = "Crate", path = "./apps/crate",
                      runtime_strategy = "container"))
  )
  writeLines("library(shiny)\nlibrary(rematch)", file.path(s$appdir, "apps", "box", "app.R"))
  writeLines("library(shiny)\nlibrary(praise)", file.path(s$appdir, "apps", "crate", "app.R"))

  project <- build_layout_suite(s$appdir, s$config)

  dockerfiles <- fs::path(project, "resources", "dockerfiles")
  expect_equal(sort(list.files(dockerfiles, all.files = TRUE, no.. = TRUE)),
               c("Dockerfile", "entrypoint.sh"))
  lines <- readLines(fs::path(dockerfiles, "Dockerfile"))
  expect_true(any(grepl("'rematch'", lines, fixed = TRUE)))
  expect_true(any(grepl("'praise'", lines, fixed = TRUE)))
  entrypoint <- fs::path(dockerfiles, "entrypoint.sh")
  expect_equal(lines[[length(lines)]],
               paste("# shinytauri: entrypoint.sh sha256",
                     unname(tools::sha256sum(entrypoint))))
})

test_that("a container suite with container.image builds", {
  skip_if_not_installed("renv")
  suite <- local_container_suite(list(image = "rocker/shiny", tag = "4.5.0"))

  project <- build_layout_suite(suite$appdir, suite$config)

  settings <- jsonlite::read_json(fs::path(project, "resources", "shinytauri.json"))
  expect_equal(settings$backend_config$container_image, "rocker/shiny")
  expect_equal(settings$backend_config$container_tag, "4.5.0")
  dockerfiles <- fs::path(project, "resources", "dockerfiles")
  expect_equal(sort(list.files(dockerfiles, all.files = TRUE, no.. = TRUE)),
               c("Dockerfile", "entrypoint.sh"))
})

test_that("the suite Dockerfile is written under folders with spaces and accents", {
  skip_if_not_installed("renv")
  s <- local_container_suite(
    root = file.path(withr::local_tempdir(), "Zoë's suite"),
    extra = list(list(id = "crate", name = "Crate", path = "./apps/crate",
                      runtime_strategy = "container"))
  )
  writeLines("library(shiny)\nlibrary(rematch)", file.path(s$appdir, "apps", "box", "app.R"))
  writeLines("library(shiny)\nlibrary(praise)", file.path(s$appdir, "apps", "crate", "app.R"))

  project <- build_layout_suite(s$appdir, s$config,
                                file.path(withr::local_tempdir(), "out dir é"))

  dockerfiles <- fs::path(project, "resources", "dockerfiles")
  lines <- readLines(fs::path(dockerfiles, "Dockerfile"))
  expect_true(any(grepl("'rematch'", lines, fixed = TRUE)))
  expect_true(any(grepl("'praise'", lines, fixed = TRUE)))
  expect_true(file.exists(fs::path(dockerfiles, "entrypoint.sh")))
})

test_that("a suite checks its container settings", {
  skip_if_not_installed("renv")
  suite <- local_container_suite(list(image = "rocker/shiny", tag = "bad tag!"))

  expect_error(build_layout_suite(suite$appdir, suite$config),
               class = "shinytauri_invalid_container_tag")
})

# --- A suite export gets a single app's checks ---

test_that("bundled R on Linux stops a suite even without a build", {
  local_layout_build()
  appdir <- withr::local_tempdir()
  config <- write_layout_suite(appdir, live_dash_apps(), strategy = "bundled")
  destdir <- file.path(withr::local_tempdir(), "out")

  expect_error(
    export_multi_app(appdir, destdir, config, platform = "linux", build = FALSE,
                     verbose = FALSE),
    class = "shinytauri_r_runtime_unsupported"
  )
  expect_false(dir.exists(destdir))
})

# A suite of two shinylive apps, `live` and `more`, whose conversions are
# counted in `rec$converted`. Returns the suite root and its config.
local_shinylive_suite <- function(env = parent.frame()) {
  local_layout_build(env = env)
  rec <- new.env()
  rec$converted <- 0
  testthat::local_mocked_bindings(
    convert_shiny_to_shinylive = function(appdir, output_dir, subdir = NULL,
                                          overwrite = FALSE, verbose = TRUE) {
      rec$converted <- rec$converted + 1
      fs::dir_create(fs::path(output_dir, subdir), recurse = TRUE)
      writeLines("<html></html>", fs::path(output_dir, subdir, "index.html"))
      fs::path_abs(output_dir)
    },
    .env = env
  )
  appdir <- withr::local_tempdir(.local_envir = env)
  config <- write_layout_suite(appdir, list(
    list(id = "live", name = "Live", path = "./apps/live"),
    list(id = "more", name = "More", path = "./apps/more")
  ), strategy = "shinylive")
  list(appdir = appdir, config = config, rec = rec)
}

test_that("another OS without a build is no cross build", {
  suite <- local_shinylive_suite()
  local_host("mac")
  destdir <- file.path(withr::local_tempdir(), "out")

  expect_no_error(
    export_multi_app(suite$appdir, destdir, suite$config, platform = "win",
                     build = FALSE, verbose = FALSE),
    class = "shinytauri_cross_build"
  )
  expect_true(file.exists(fs::path(destdir, "apps-manifest.json")))
})

test_that("another OS with a build stops before staging", {
  suite <- local_shinylive_suite()
  local_host("mac")
  destdir <- file.path(withr::local_tempdir(), "out")

  expect_error(
    export_multi_app(suite$appdir, destdir, suite$config, platform = "win",
                     build = TRUE, verbose = FALSE),
    class = "shinytauri_cross_build"
  )
  expect_false(dir.exists(destdir))
  expect_equal(suite$rec$converted, 0)
})

# Run `code`, muffling each warning for which `matches(w)` is TRUE, and
# return how many there were.
count_warnings <- function(code, matches) {
  rec <- new.env()
  rec$n <- 0
  withCallingHandlers(
    code,
    warning = function(w) {
      if (matches(w)) {
        rec$n <- rec$n + 1
        invokeRestart("muffleWarning")
      }
    }
  )
  rec$n
}

test_that("two container apps warn once about the engine", {
  skip_if_not_installed("renv")
  local_layout_build()
  local_mocked_bindings(
    validate_container_available = function(...) cli::cli_abort("no engine")
  )
  appdir <- withr::local_tempdir()
  config <- write_layout_suite(appdir, list(
    list(id = "dash", name = "Dash", path = "./apps/dash"),
    list(id = "box", name = "Box", path = "./apps/box")
  ), strategy = "container")
  destdir <- file.path(withr::local_tempdir(), "out")

  n <- count_warnings(
    export_multi_app(appdir, destdir, config, build = FALSE, verbose = FALSE),
    function(w) inherits(w, "shinytauri_container_engine_unavailable")
  )

  expect_equal(n, 1)
})

test_that("two system R apps warn once about R", {
  skip_if_not_installed("renv")
  local_layout_build()
  local_mocked_bindings(
    validate_r_available = function() cli::cli_abort("no Rscript")
  )
  appdir <- withr::local_tempdir()
  config <- write_layout_suite(appdir, list(
    list(id = "dash", name = "Dash", path = "./apps/dash"),
    list(id = "admin", name = "Admin", path = "./apps/admin")
  ), strategy = "system")
  destdir <- file.path(withr::local_tempdir(), "out")

  n <- count_warnings(
    export_multi_app(appdir, destdir, config, build = FALSE, verbose = FALSE),
    function(w) grepl("Runtime not available on build machine",
                      conditionMessage(w), fixed = TRUE)
  )

  expect_equal(n, 1)
})

test_that("per-app typos stop before staging", {
  local_layout_build()
  appdir <- withr::local_tempdir()
  typos <- list(
    list(set = list(runtime_strategy = "auto_download"),
         message = "Invalid runtime strategy"),
    list(set = list(runtime_strategy = "Shinylive"),
         message = "Invalid runtime strategy"),
    list(set = list(type = "python"), message = "Invalid app_type")
  )

  for (typo in typos) {
    config <- write_layout_suite(appdir, live_dash_apps())
    config$apps[[2]] <- utils::modifyList(config$apps[[2]], typo$set)
    destdir <- file.path(withr::local_tempdir(), "out")

    expect_error(
      export_multi_app(appdir, destdir, config, build = FALSE, verbose = FALSE),
      typo$message, fixed = TRUE
    )
    expect_false(dir.exists(destdir))
  }
})

test_that("a legacy per-app type still exports", {
  local_layout_build()
  appdir <- withr::local_tempdir()
  config <- write_layout_suite(appdir, list(
    list(id = "live", name = "Live", path = "./apps/live", type = "r-shinylive"),
    list(id = "more", name = "More", path = "./apps/more")
  ), strategy = "shinylive")
  destdir <- file.path(withr::local_tempdir(), "out")

  n <- count_warnings(
    export_multi_app(appdir, destdir, config, build = FALSE, verbose = FALSE),
    function(w) inherits(w, "shinytauri_deprecated_app_type")
  )

  expect_gte(n, 1)
  manifest <- jsonlite::read_json(fs::path(destdir, "apps-manifest.json"))
  expect_equal(manifest$apps[[1]]$type, "r-shiny")
  expect_equal(manifest$apps[[1]]$runtime_strategy, "shinylive")
})

test_that("a suite's bundled R apps install from every app's repositories", {
  local_no_tauri_lookup()
  local_no_r_lookup()
  local_host("mac")
  local_suite_build_ok()
  local_no_cached_runtime()
  appdir <- withr::local_tempdir()
  for (id in c("first", "second")) {
    dir.create(file.path(appdir, "apps", id), recursive = TRUE)
    writeLines("library(shiny)", file.path(appdir, "apps", id, "app.R"))
  }
  config <- list(
    app = list(name = "Suite", version = "1.0.0"),
    build = list(type = "r-shiny", runtime_strategy = "bundled"),
    apps = list(
      list(id = "first", name = "First", path = "./apps/first"),
      list(id = "second", name = "Second", path = "./apps/second")
    )
  )
  cran <- "https://cloud.r-project.org"
  bioc <- c("https://bioc.example/soft", "https://bioc.example/ann")
  embed <- mockery::mock(invisible(TRUE))

  local_mocked_bindings(
    resolve_app_dependencies = function(appdir, app_type, runtime_strategy, config, ...) {
      second <- grepl("second", appdir)
      list(language = "r", packages = "pkg",
           repos = if (second) c(cran, bioc) else cran, bioconductor = NULL)
    },
    generate_dependency_manifest = function(...) '{"schema_version":"2"}',
    embed_r_runtime = function(output_dir, packages, repos, ...) {
      embed(repos = repos)
      invisible(TRUE)
    },
    process_templates = function(...) invisible(TRUE),
    build_for_platforms = function(...) invisible(TRUE),
    validate_build_output = function(...) invisible(TRUE)
  )

  export_multi_app(appdir = appdir, destdir = withr::local_tempdir(), config = config,
                   app_name = "Suite", platform = "mac", arch = "arm64",
                   build = TRUE, overwrite = TRUE, verbose = FALSE)

  expect_equal(mockery::mock_args(embed)[[1]]$repos, c(cran, bioc))
})

test_that("a suite's system app with a Bioconductor package asks for the per-user release", {
  skip_if_not_installed("renv")
  cran <- local_cran_repo("shiny")
  local_fake_bioc(soft = "Biostrings")
  local_mocked_bindings(query_sysreqs = function(...) character(0))
  appdir <- withr::local_tempdir()
  sources <- c(plain = "library(shiny)", seq = "library(shiny)\nlibrary(Biostrings)")
  for (id in names(sources)) {
    dir.create(file.path(appdir, "apps", id), recursive = TRUE)
    writeLines(sources[[id]], file.path(appdir, "apps", id, "app.R"))
  }
  config <- list(
    app = list(name = "Suite", version = "1.0.0"),
    build = list(type = "r-shiny", runtime_strategy = "system"),
    apps = list(
      list(id = "plain", name = "Plain", path = "./apps/plain"),
      list(id = "seq", name = "Seq", path = "./apps/seq")
    ),
    dependencies = list(auto_detect = TRUE, r = list(repos = list(cran)))
  )

  # Each user's R chooses its Bioconductor release from the dependency file's
  # table, so only the app that uses Bioconductor gets one.
  destdir <- file.path(withr::local_tempdir(), "out")
  suppressMessages(export_multi_app(
    appdir = appdir, destdir = destdir, config = config, app_name = "Suite",
    build = FALSE, overwrite = TRUE, verbose = FALSE
  ))

  read_deps <- function(id) {
    jsonlite::read_json(file.path(destdir, "apps", id, "dependencies.json"))
  }
  bioc <- read_deps("seq")$bioconductor
  expect_true(bioc$per_user)
  # fake_map() without its future row.
  expect_length(bioc$releases, 4)
  expect_null(read_deps("plain")$bioconductor)
})

# --- Container image of a suite ---

# Build a suite of R apps through build_multi_app(), with the templates real
# and the Tauri build, the engine and the network faked. `deps` holds each
# app's resolved dependencies by id; returns the build directory.
build_suite_with_deps <- function(config, deps, env = parent.frame()) {
  appdir <- withr::local_tempdir(.local_envir = env)
  for (a in config$apps) {
    dir.create(file.path(appdir, "apps", a$id), recursive = TRUE)
    writeLines("library(shiny)", file.path(appdir, "apps", a$id, "app.R"))
  }
  dest <- withr::local_tempdir(.local_envir = env)
  local_layout_build(env = env)
  testthat::local_mocked_bindings(
    resolve_app_dependencies = function(appdir, app_type, runtime_strategy, config, ...) {
      deps[[basename(appdir)]]
    },
    query_sysreqs = function(...) character(0),
    embed_r_runtime = function(...) invisible(TRUE),
    validate_container_available = function(...) "docker",
    .env = env
  )
  export_multi_app(appdir = appdir, destdir = dest, config = config,
                   app_name = "Suite", platform = "mac", arch = "arm64",
                   build = TRUE, overwrite = TRUE, verbose = FALSE)
  dest
}

test_that("a suite's container image installs every container app's packages", {
  bioc <- c("https://bioconductor.org/packages/3.24/bioc",
            "https://bioconductor.org/packages/3.24/data/annotation")
  config <- list(
    app = list(name = "Suite", version = "1.0.0"),
    build = list(type = "r-shiny", runtime_strategy = "container"),
    apps = list(
      list(id = "plots", name = "Plots", path = "./apps/plots"),
      list(id = "seq", name = "Seq", path = "./apps/seq")
    )
  )
  deps <- list(
    plots = list(language = "r", packages = "ggplot2", repos = "https://cloud.r-project.org"),
    seq = list(language = "r", packages = "Biostrings",
               repos = c("https://cloud.r-project.org", bioc))
  )
  dest <- build_suite_with_deps(config, deps)

  lines <- readLines(file.path(dest, "tauri-app", "resources", "dockerfiles", "Dockerfile"))
  install <- grep("^RUN .*install.packages\\(c\\(", lines, value = TRUE)
  expect_length(install, 1)
  expect_match(install, "'ggplot2', 'Biostrings'", fixed = TRUE)
  expect_match(install, "^RUN . /etc/os-release && ")
  expect_match(install, "packagemanager.posit.co/bioconductor/__linux__/${VERSION_CODENAME}/latest/packages/3.24/",
               fixed = TRUE)
})

test_that("a suite whose default strategy is not container still copies the Dockerfile for its container app", {
  config <- list(
    app = list(name = "Suite", version = "1.0.0"),
    build = list(type = "r-shiny", runtime_strategy = "bundled"),
    apps = list(
      list(id = "plots", name = "Plots", path = "./apps/plots"),
      list(id = "seq", name = "Seq", path = "./apps/seq", runtime_strategy = "container")
    )
  )
  deps <- list(
    plots = list(language = "r", packages = "scales", repos = "https://cloud.r-project.org"),
    seq = list(language = "r", packages = "ggplot2", repos = "https://cloud.r-project.org")
  )
  dest <- build_suite_with_deps(config, deps)

  lines <- readLines(file.path(dest, "tauri-app", "resources", "dockerfiles", "Dockerfile"))
  install <- grep("^RUN .*install.packages\\(c\\(", lines, value = TRUE)
  expect_match(install, "'ggplot2'", fixed = TRUE)
  expect_no_match(install, "scales", fixed = TRUE)
})

# --- Suite Dockerfile: language choice, empty case, merged repositories ---

# A build directory holding each app's dependencies.json, and the config
# naming the apps. `deps` is a named list of parsed dependency files.
suite_build_dir <- function(deps, env = parent.frame()) {
  out <- withr::local_tempdir(.local_envir = env)
  for (id in names(deps)) {
    fs::dir_create(fs::path(out, "resources", "apps", id), recurse = TRUE)
    jsonlite::write_json(deps[[id]],
                         fs::path(out, "resources", "apps", id, "dependencies.json"),
                         auto_unbox = TRUE)
  }
  out
}

suite_config <- function(ids) {
  list(apps = lapply(ids, function(id) list(id = id)))
}

test_that("a suite with no container app writes no Dockerfile", {
  local_no_r_lookup()
  out <- suite_build_dir(list(a = list(language = "r", packages = "ggplot2")))
  copy_suite_dockerfile(out, suite_config("a"), "r-shiny", "bundled", "r-shiny",
                        verbose = FALSE)
  expect_false(fs::dir_exists(fs::path(out, "resources", "dockerfiles")))
})

test_that("a suite whose container apps have no dependency file says the image installs no app packages", {
  local_no_r_lookup()
  out <- suite_build_dir(list())
  config <- suite_config(c("a", "b"))
  # The outer suppressMessages() keeps the other progress lines out of the
  # test output.
  suppressMessages(expect_message(
    copy_suite_dockerfile(out, config, c("r-shiny", "r-shiny"), c("container", "container"),
                          "r-shiny", verbose = TRUE),
    "No container app in this suite has a dependency file"
  ))
  lines <- readLines(fs::path(out, "resources", "dockerfiles", "Dockerfile"))
  expect_false(any(grepl("App-specific", lines, fixed = TRUE)))

  out2 <- suite_build_dir(list())
  expect_no_message(
    copy_suite_dockerfile(out2, config, c("r-shiny", "r-shiny"), c("container", "container"),
                          "r-shiny", verbose = FALSE)
  )
})

test_that("a mixed suite's image is for the default type's language and names the apps left out", {
  local_no_r_lookup()
  local_mocked_bindings(query_sysreqs = function(...) character(0))
  deps <- list(
    py = list(language = "python", packages = "pandas", requirements = "pandas"),
    r1 = list(language = "r", packages = "ggplot2", repos = "https://cloud.r-project.org"),
    r2 = list(language = "r", packages = "scales", repos = "https://cloud.r-project.org")
  )
  out <- suite_build_dir(deps)
  config <- suite_config(c("py", "r1", "r2"))
  types <- c("py-shiny", "r-shiny", "r-shiny")

  expect_warning(
    copy_suite_dockerfile(out, config, types, rep("container", 3), "r-shiny",
                          verbose = FALSE),
    class = "shinytauri_suite_mixed_container_languages"
  )
  lines <- readLines(fs::path(out, "resources", "dockerfiles", "Dockerfile"))
  expect_true(any(grepl("ggplot2', 'scales", lines, fixed = TRUE)))
  expect_false(any(grepl("pandas", lines, fixed = TRUE)))

  out2 <- suite_build_dir(deps)
  cnd <- tryCatch(
    copy_suite_dockerfile(out2, config, types, rep("container", 3), "r-shiny",
                          verbose = FALSE),
    shinytauri_suite_mixed_container_languages = function(e) e
  )
  expect_match(conditionMessage(cnd), "py", fixed = TRUE)
  expect_match(conditionMessage(cnd), "runs R apps only", fixed = TRUE)
  expect_match(conditionMessage(cnd), "cannot start from it", fixed = TRUE)
  expect_match(conditionMessage(cnd), "another runtime strategy", fixed = TRUE)
  expect_match(conditionMessage(cnd), "suite of their own", fixed = TRUE)
})

test_that("a suite whose default type has no container app uses the first container app's language", {
  deps <- list(
    py = list(language = "python", packages = "pandas", requirements = "pandas"),
    r1 = list(language = "r", packages = "ggplot2")
  )
  out <- suite_build_dir(deps)
  suppressWarnings(
    copy_suite_dockerfile(out, suite_config(c("py", "r1")), c("py-shiny", "r-shiny"),
                          c("container", "bundled"), "r-shiny", verbose = FALSE)
  )
  lines <- readLines(fs::path(out, "resources", "dockerfiles", "Dockerfile"))
  expect_true(any(grepl("pip install", lines, fixed = TRUE)))
  expect_false(any(grepl("ggplot2", lines, fixed = TRUE)))
})

test_that("a suite image merges CRAN, Bioconductor and r-universe repositories without duplicates", {
  local_no_r_lookup()
  local_mocked_bindings(query_sysreqs = function(...) character(0))
  cran <- "https://cloud.r-project.org"
  bioc <- "https://bioconductor.org/packages/3.24/bioc"
  universe <- "https://acme.r-universe.dev"
  deps <- list(
    a = list(language = "r", packages = c("ggplot2", "Biostrings"), repos = c(cran, bioc)),
    b = list(language = "r", packages = c("ggplot2", "acme"), repos = c(cran, universe, bioc))
  )
  out <- suite_build_dir(deps)
  copy_suite_dockerfile(out, suite_config(c("a", "b")), c("r-shiny", "r-shiny"),
                        c("container", "container"), "r-shiny", verbose = FALSE)

  lines <- readLines(fs::path(out, "resources", "dockerfiles", "Dockerfile"))
  run <- grep("^RUN .*install.packages\\(c\\(", lines, value = TRUE)
  expect_match(run, "c('ggplot2', 'Biostrings', 'acme')", fixed = TRUE)
  expect_equal(lengths(regmatches(run, gregexpr("packages/3.24/bioc", run, fixed = TRUE))), 1)
  expect_equal(lengths(regmatches(run, gregexpr("acme.r-universe.dev", run, fixed = TRUE))), 1)
  expect_no_match(run, "cloud.r-project.org", fixed = TRUE)
})

test_that("a suite image warns when container apps pin one Python package differently", {
  deps <- list(
    a = list(language = "python", packages = "pandas", requirements = "pandas==1.5.0"),
    b = list(language = "python", packages = "pandas", requirements = "pandas==2.0.0")
  )
  out <- suite_build_dir(deps)
  cnd <- tryCatch(
    copy_suite_dockerfile(out, suite_config(c("a", "b")), c("py-shiny", "py-shiny"),
                          c("container", "container"), "py-shiny", verbose = FALSE),
    shinytauri_suite_conflicting_requirements = function(e) e
  )
  expect_s3_class(cnd, "shinytauri_suite_conflicting_requirements")
  expect_match(conditionMessage(cnd), "pandas", fixed = TRUE)
  expect_match(conditionMessage(cnd), "a (pandas==1.5.0)", fixed = TRUE)
  expect_match(conditionMessage(cnd), "b (pandas==2.0.0)", fixed = TRUE)

  # Both specs still reach pip, as before.
  suppressWarnings(copy_suite_dockerfile(
    out, suite_config(c("a", "b")), c("py-shiny", "py-shiny"),
    c("container", "container"), "py-shiny", verbose = FALSE))
  lines <- readLines(fs::path(out, "resources", "dockerfiles", "Dockerfile"))
  expect_true(any(grepl("pandas==1.5.0", lines, fixed = TRUE) & grepl("pandas==2.0.0", lines, fixed = TRUE)))
})

test_that("the conflicting-requirements warning names the right apps when one has no dependency file", {
  deps <- list(
    beta = list(language = "python", packages = "pandas", requirements = "pandas==1.5.0"),
    gamma = list(language = "python", packages = "pandas", requirements = "pandas==2.0.0")
  )
  out <- suite_build_dir(deps)
  cnd <- tryCatch(
    copy_suite_dockerfile(out, suite_config(c("alpha", "beta", "gamma")),
                          rep("py-shiny", 3), rep("container", 3), "py-shiny",
                          verbose = FALSE),
    shinytauri_suite_conflicting_requirements = function(e) e
  )
  expect_s3_class(cnd, "shinytauri_suite_conflicting_requirements")
  expect_match(conditionMessage(cnd), "beta (pandas==1.5.0)", fixed = TRUE)
  expect_match(conditionMessage(cnd), "gamma (pandas==2.0.0)", fixed = TRUE)
  expect_no_match(conditionMessage(cnd), "alpha", fixed = TRUE)
})

# A suite of two apps, a and b. App a has a _brand.yml of its own; the suite's
# root has a dark one unless `root_brand` is FALSE.
local_branded_suite <- function(root_brand = TRUE, env = parent.frame()) {
  appdir <- withr::local_tempdir(.local_envir = env)
  for (id in c("a", "b")) {
    dir.create(file.path(appdir, "apps", id), recursive = TRUE)
    writeLines("library(shiny)\nshinyApp(ui=fluidPage(), server=function(i,o){})",
               file.path(appdir, "apps", id, "app.R"))
  }
  if (root_brand) {
    yaml::write_yaml(
      list(color = list(background = "#222222", foreground = "#ffffff", primary = "#375a7f")),
      file.path(appdir, "_brand.yml")
    )
  }
  yaml::write_yaml(list(color = list(primary = "#ff6600")),
                   file.path(appdir, "apps", "a", "_brand.yml"))
  appdir
}

branded_suite_config <- function() {
  list(
    app = list(name = "Suite", version = "1.0.0"),
    build = list(type = "r-shiny", runtime_strategy = "system"),
    apps = list(
      list(id = "a", name = "A", path = "./apps/a"),
      list(id = "b", name = "B", path = "./apps/b")
    )
  )
}

# Export a branded suite with the Tauri build stubbed, then render its
# launcher with the brand and apps the build was given.
# `page` names the page to return, read from ui/.
render_branded_launcher <- function(appdir, page = "launcher.html", env = parent.frame()) {
  destdir <- file.path(withr::local_tempdir(.local_envir = env), "out")
  seen <- new.env()
  mockery::stub(export_multi_app, "build_multi_app", function(...) {
    args <- list(...)
    seen$brand <- args$brand
    seen$apps <- args$apps_manifest
    d <- file.path(destdir, "tauri-app")
    fs::dir_create(d)
    d
  })
  export_multi_app(appdir = appdir, destdir = destdir, config = branded_suite_config(),
                   app_name = "Suite", runtime_strategy = "system",
                   build = TRUE, overwrite = TRUE, verbose = FALSE)
  out <- withr::local_tempdir(.local_envir = env)
  process_templates(out, "Suite", "r-shiny", runtime_strategy = "system",
                    config = list(app = list(version = "1.0.0")),
                    is_multi_app = TRUE, apps_manifest = seen$apps,
                    brand = seen$brand, verbose = FALSE)
  paste(readLines(file.path(out, "ui", page)), collapse = "\n")
}

test_that("each app's theme comes from its own brand, else the suite's", {
  skip_if_not_installed("renv")
  local_layout_build()
  appdir <- local_branded_suite()
  destdir <- file.path(withr::local_tempdir(), "out")
  export_multi_app(appdir = appdir, destdir = destdir, config = branded_suite_config(),
                   app_name = "Suite", runtime_strategy = "system",
                   build = FALSE, overwrite = TRUE, verbose = FALSE)
  apps <- jsonlite::read_json(file.path(destdir, "apps-manifest.json"))$apps
  # App a's own brand sets only a primary colour, so its neutrals are today's.
  expect_identical(apps[[1]]$theme$primary, "#ff6600")
  expect_identical(apps[[1]]$theme$background, "#f8fafc")
  expect_identical(apps[[2]]$theme$primary, "#375a7f")
  expect_identical(apps[[2]]$theme$background, "#222222")
  expect_identical(apps[[2]]$theme$splash_background, "#222222")
})

test_that("the launcher uses the suite root's brand, else the first app's", {
  skip_if_not_installed("renv")
  skip_if_not_installed("mockery")
  local_layout_build()
  launcher <- render_branded_launcher(local_branded_suite())
  expect_match(launcher, "--se-background: #222222;", fixed = TRUE)
  expect_match(launcher, "--se-primary: #375a7f;", fixed = TRUE)

  launcher <- render_branded_launcher(local_branded_suite(root_brand = FALSE))
  expect_match(launcher, "--se-background: #f8fafc;", fixed = TRUE)
  expect_match(launcher, "--se-primary: #ff6600;", fixed = TRUE)
})

test_that("a suite's startup page gets every app's theme by id", {
  vars <- generate_template_variables(
    app_name = "Suite", app_slug = "suite", app_type = "r-shiny",
    runtime_strategy = "system", icon = NULL, backend_module = "native-r",
    brand = NULL, config = list(app = list(version = "1.0.0")), is_multi_app = TRUE,
    apps_manifest = list(
      list(id = "a", name = "A", theme = list(primary = "#ff6600")),
      list(id = "b", name = "B", theme = list(primary = "#375a7f"))
    )
  )
  expect_identical(vars$app_themes_json, '{"a":{"primary":"#ff6600"},"b":{"primary":"#375a7f"}}')

  single <- generate_template_variables(
    app_name = "App", app_slug = "app", app_type = "r-shiny",
    runtime_strategy = "system", icon = NULL, backend_module = "native-r",
    brand = NULL, config = list(app = list(version = "1.0.0"))
  )
  expect_identical(single$app_themes_json, "{}")
})

# --- Each app's own brand, read once by the export ---

# Export the suite without a build and return the `apps` of its
# apps-manifest.json, named by id.
stage_suite_manifest <- function(appdir, config) {
  destdir <- file.path(withr::local_tempdir(), "out")
  export_multi_app(appdir, destdir, config, build = FALSE, overwrite = TRUE,
                   verbose = FALSE)
  apps <- jsonlite::read_json(file.path(destdir, "apps-manifest.json"))$apps
  names(apps) <- vapply(apps, function(a) a$id, character(1))
  apps
}

test_that("broken suite brand files each warn once", {
  skip_if_not_installed("renv")
  local_layout_build()
  appdir <- file.path(withr::local_tempdir(), "suite")
  # The first app is dash, a system app.
  config <- write_layout_suite(appdir, rev(live_dash_apps()))
  writeLines("color: [", fs::path(appdir, "_brand.yml"))
  writeLines("color: [", fs::path(appdir, "apps", "dash", "_brand.yml"))

  warnings <- testthat::capture_warnings(project <- build_layout_suite(appdir, config))

  # The export reads each file once and gives the build an empty brand, so
  # process_templates() does not read them again.
  expect_length(grep("Failed to parse", warnings, fixed = TRUE), 2L)
  launcher <- readLines(fs::path(project, "ui", "launcher.html"), encoding = "UTF-8")
  expect_true(any(grepl("--se-primary: #2563eb;", launcher, fixed = TRUE)))
  expect_true(any(grepl("--se-background: #f8fafc;", launcher, fixed = TRUE)))
})

test_that("an app's brand reaches the pages only as colours", {
  skip_if_not_installed("renv")
  skip_if_not_installed("mockery")
  local_layout_build()
  appdir <- local_branded_suite(root_brand = FALSE)
  yaml::write_yaml(list(color = list(background = "</script><script>x</script>")),
                   file.path(appdir, "apps", "a", "_brand.yml"))

  apps <- stage_suite_manifest(appdir, branded_suite_config())

  expect_identical(apps$a$theme$background, "#f8fafc")
  for (page in c("launcher.html", "lifecycle.html")) {
    expect_no_match(render_branded_launcher(appdir, page), "</script><script>x",
                    fixed = TRUE)
  }
})

test_that("a branded suite reaches the built pages", {
  skip_if_not_installed("renv")
  local_layout_build()
  appdir <- file.path(withr::local_tempdir(), "suite")
  config <- write_layout_suite(appdir, live_dash_apps())
  # The suite's brand and app alpha's, here dash; live has none.
  writeLines('color:\n  background: "#222222"\n  foreground: "#ffffff"\n  primary: "#375a7f"',
             fs::path(appdir, "_brand.yml"))
  writeLines('color:\n  background: "#1a1a2e"\n  foreground: "#eeeeee"\n  primary: "#e94560"',
             fs::path(appdir, "apps", "dash", "_brand.yml"))

  project <- build_layout_suite(appdir, config)

  # The JSON a page's script line `var <name> = <json>;` holds.
  script_json <- function(page, name) {
    lines <- readLines(fs::path(project, "ui", page), encoding = "UTF-8")
    line <- trimws(grep(paste0("var ", name, " = "), lines, fixed = TRUE, value = TRUE))
    expect_length(line, 1L)
    json <- sub(paste0("^var ", name, " = (.*);$"), "\\1", line)
    jsonlite::fromJSON(json, simplifyVector = FALSE)
  }
  launcher <- readLines(fs::path(project, "ui", "launcher.html"), encoding = "UTF-8")
  expect_true(any(grepl("--se-background: #222222;", launcher, fixed = TRUE)))
  expect_true(any(grepl("--se-foreground: #ffffff;", launcher, fixed = TRUE)))

  apps <- script_json("launcher.html", "apps")
  names(apps) <- vapply(apps, function(a) a$id, character(1))
  expect_identical(apps$dash$theme$primary, "#e94560")
  expect_identical(apps$live$theme$primary, "#375a7f")

  themes <- script_json("lifecycle.html", "appThemes")
  expect_identical(themes$dash$background, "#1a1a2e")
  expect_identical(themes$dash$foreground, "#eeeeee")
  expect_identical(themes$dash$primary, "#e94560")
  expect_identical(themes$live$background, "#222222")
})

test_that("a broken root brand falls back to a shinylive first app's through the export", {
  skip_if_not_installed("renv")
  local_layout_build()
  appdir <- file.path(withr::local_tempdir(), "suite")
  config <- write_layout_suite(appdir, live_dash_apps())
  writeLines("color: [", fs::path(appdir, "_brand.yml"))
  writeLines('color:\n  primary: "#222222"', fs::path(appdir, "apps", "live", "_brand.yml"))

  warnings <- testthat::capture_warnings(project <- build_layout_suite(appdir, config))

  # The search order: the root, then the first app's source folder.
  expect_length(grep("Failed to parse", warnings, fixed = TRUE), 1L)
  launcher <- readLines(fs::path(project, "ui", "launcher.html"), encoding = "UTF-8")
  expect_true(any(grepl("--se-primary: #222222;", launcher, fixed = TRUE)))
})

test_that("an app's own brand is read from a folder with spaces and accents", {
  skip_if_not_installed("renv")
  local_layout_build()
  appdir <- file.path(withr::local_tempdir(), "Zoë's suite")
  config <- write_layout_suite(appdir, live_dash_apps("./apps/Zoë's Dash"))
  writeLines('color:\n  primary: "#e94560"',
             fs::path(appdir, "apps", "Zoë's Dash", "_brand.yml"))

  apps <- stage_suite_manifest(appdir, config)

  expect_identical(apps$dash$theme$primary, "#e94560")
  expect_identical(apps$live$theme$primary, "#2563eb")
})

test_that("an app's own brand can name a palette colour", {
  skip_if_not_installed("renv")
  local_layout_build()
  appdir <- file.path(withr::local_tempdir(), "suite")
  config <- write_layout_suite(appdir, live_dash_apps())
  writeLines(c("color:", "  palette:", '    rose: "#e94560"', "  primary: rose"),
             fs::path(appdir, "apps", "dash", "_brand.yml"))

  apps <- stage_suite_manifest(appdir, config)

  expect_identical(apps$dash$theme$primary, "#e94560")
})

test_that("the suite's splash colour wins over an app's own brand, with readable text", {
  skip_if_not_installed("renv")
  local_layout_build()
  appdir <- file.path(withr::local_tempdir(), "suite")
  config <- write_layout_suite(appdir, live_dash_apps())
  config$splash <- list(background = "#ffffff")
  writeLines('color:\n  background: "#1a1a2e"\n  foreground: "#eeeeee"',
             fs::path(appdir, "apps", "dash", "_brand.yml"))

  theme <- stage_suite_manifest(appdir, config)$dash$theme

  expect_identical(theme$background, "#1a1a2e")
  expect_identical(theme$splash_background, "#ffffff")
  # contrast_ratio() reads a missing colour as black, so check both are there.
  expect_type(theme$splash_foreground, "character")
  expect_type(theme$splash_text, "character")
  expect_gte(contrast_ratio(theme$splash_foreground, "#ffffff"), 4.5)
  expect_gte(contrast_ratio(theme$splash_text, "#ffffff"), 4.5)
})

test_that("a Bootswatch theme that bslib cannot give is reported once per export", {
  skip_if_not_installed("renv")
  local_layout_build()
  rm(list = ls(brand_preset_cache), envir = brand_preset_cache)
  withr::defer(rm(list = ls(brand_preset_cache), envir = brand_preset_cache))
  local_mocked_bindings(bslib_installed = function() FALSE)
  appdir <- file.path(withr::local_tempdir(), "suite")
  config <- write_layout_suite(appdir, live_dash_apps())
  preset <- c("defaults:", "  shiny:", "    theme:", "      preset: darkly")
  for (dir in c(appdir, fs::path(appdir, "apps", c("live", "dash")))) {
    writeLines(preset, fs::path(dir, "_brand.yml"))
  }

  msgs <- testthat::capture_messages(project <- build_layout_suite(appdir, config))

  expect_length(grep("Ignoring the", msgs, fixed = TRUE), 1L)
  launcher <- readLines(fs::path(project, "ui", "launcher.html"), encoding = "UTF-8")
  expect_true(any(grepl("--se-background: #f8fafc;", launcher, fixed = TRUE)))
})
