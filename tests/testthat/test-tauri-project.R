# The generated Tauri project: the wrapper source, the app files and
# resources/shinytauri.json.

demo_vars <- function(app_name = "Demo App") {
  generate_template_variables(
    app_name = app_name, app_slug = "demo-app", app_type = "r-shiny",
    runtime_strategy = "system", icon = NULL, backend_module = "native-r",
    brand = list(), config = list()
  )
}

test_that("setup_tauri_project copies only the wrapper source", {
  out <- withr::local_tempdir(); setup_tauri_project(out, verbose = FALSE)
  expect_true(all(file.exists(file.path(out, "src-tauri", c("build.rs", "src/lib.rs", "capabilities/shell-pages.json", "icons/icon.icns")))))
  expect_false(any(file.exists(file.path(out, "src-tauri", c("target", "gen", "permissions", "examples", "tests", "tauri.conf.json", "Cargo.toml", "Cargo.lock")))))
  expect_true(dir.exists(file.path(out, "ui")) && dir.exists(file.path(out, "resources")))
})

test_that("the macOS files allow the camera and microphone and say why", {
  out <- withr::local_tempdir(); setup_tauri_project(out, verbose = FALSE)
  read <- function(name) {
    paste(readLines(file.path(out, "src-tauri", name)), collapse = " ")
  }
  for (key in c("camera", "audio-input")) {
    expect_match(read("entitlements.plist"),
                 paste0("<key>com.apple.security.device.", key, "</key>\\s*<true/>"))
  }
  for (key in c("NSCameraUsageDescription", "NSMicrophoneUsageDescription")) {
    expect_match(read("Info.plist"), paste0("<key>", key, "</key>\\s*<string>[^<]+</string>"))
  }
  # tauri.conf.json names the first one; Tauri finds the second by itself.
  conf <- tauri_conf("Demo App", "demo-app", "1.0.0", "com.shinytauri.demo-app", list(), "app")
  expect_equal(conf$bundle$macOS$entitlements, "entitlements.plist")
})

test_that("setup_tauri_project returns the output folder invisibly", {
  out <- withr::local_tempdir()
  result <- withVisible(setup_tauri_project(out, verbose = FALSE))
  expect_false(result$visible)
  expect_equal(result$value, out)
})

test_that("the generated project grants the two commands to the shell pages only", {
  out <- withr::local_tempdir(); setup_tauri_project(out, verbose = FALSE)
  cap <- jsonlite::read_json(file.path(out, "src-tauri", "capabilities", "shell-pages.json"))
  expect_equal(cap$identifier, "shell-pages")
  expect_true(cap$local)
  expect_equal(cap$windows, list("main"))
  expect_null(cap$remote)
  expect_setequal(unlist(cap$permissions), c("allow-lifecycle-action", "allow-lifecycle-next"))
  expect_snapshot(cat(readLines(file.path(out, "src-tauri", "capabilities", "shell-pages.json")), sep = "\n"))
})

test_that("the generated project grants usage_next to the usage window only", {
  out <- withr::local_tempdir(); setup_tauri_project(out, verbose = FALSE)
  capability <- function(name) {
    jsonlite::read_json(file.path(out, "src-tauri", "capabilities", paste0(name, ".json")))
  }
  cap <- capability("usage-page")
  expect_equal(cap$identifier, "usage-page")
  expect_true(cap$local)
  expect_equal(cap$windows, list("usage"))
  expect_null(cap$remote)
  expect_equal(cap$permissions, list("allow-usage-next"))

  shell <- capability("shell-pages")
  expect_equal(shell$windows, list("main"))
  expect_setequal(unlist(shell$permissions), c("allow-lifecycle-action", "allow-lifecycle-next"))

  # Tauri loads only the capabilities the settings list.
  conf <- tauri_conf("Demo App", "demo-app", "1.0.0", "com.shinytauri.demo-app", list(), "nsis")
  conf <- jsonlite::read_json(write_tauri_conf(out, conf))
  expect_equal(conf$app$security$capabilities, list("shell-pages", "usage-page"))
})

test_that("copy_app_files turns a symlinked folder into real files", {
  skip_on_os("windows")
  root <- withr::local_tempdir()
  app <- file.path(root, "app")
  shared <- file.path(root, "shared")
  dir.create(app)
  dir.create(shared)
  writeLines("library(shiny)", file.path(app, "app.R"))
  writeLines(c("x,y", "1,2"), file.path(shared, "x.csv"))
  file.symlink("../shared", file.path(app, "data"))
  # A symlinked folder further down the tree too.
  dir.create(file.path(app, "www"))
  file.symlink("../../shared", file.path(app, "www", "data"))
  out <- withr::local_tempdir()

  copy_app_files(app, out, "r-shiny", "system", verbose = FALSE)

  for (data in file.path(out, "resources", "app", c("data", "www/data"))) {
    expect_true(dir.exists(data))
    expect_identical(Sys.readlink(data), "")
    expect_identical(Sys.readlink(file.path(data, "x.csv")), "")
    expect_identical(
      unname(tools::md5sum(file.path(data, "x.csv"))),
      unname(tools::md5sum(file.path(shared, "x.csv")))
    )
  }
  expect_true(file.exists(file.path(out, "resources", "app", "app.R")))
})

test_that("copy_app_files checks the entry file or the shinylive site", {
  app <- withr::local_tempdir()
  writeLines("x", file.path(app, "helpers.R"))
  out <- withr::local_tempdir()
  expect_error(
    copy_app_files(app, out, "r-shiny", "system", verbose = FALSE),
    class = "shinytauri_app_entry_missing"
  )
  expect_error(
    copy_app_files(app, out, "r-shiny", "shinylive", verbose = FALSE),
    class = "shinytauri_shinylive_site_missing"
  )

  # Any one of the three R entry files is enough.
  for (entry in c("app.R", "server.R", "ui.R")) {
    one <- withr::local_tempdir()
    writeLines("library(shiny)", file.path(one, entry))
    expect_no_error(copy_app_files(one, out, "r-shiny", "system", verbose = FALSE))
    expect_true(file.exists(file.path(out, "resources", "app", entry)))
  }

  site <- withr::local_tempdir()
  writeLines("<html></html>", file.path(site, "index.html"))
  expect_no_error(copy_app_files(site, out, "r-shiny", "shinylive", verbose = FALSE))
  expect_true(file.exists(file.path(out, "resources", "app", "index.html")))
})

test_that("shinytauri.json carries the backend settings", {
  expected <- '{
    "app_name": "Demo App",
    "app_slug": "demo-app",
    "app_version": "1.0.0",
    "backend": "native-r",
    "backend_config": {
      "runtime_strategy": "system",
      "app_type": "r-shiny",
      "app_slug": "demo-app",
      "prompt_before_install": false,
      "prompt_runtime_version": false,
      "startup_timeout": 180000
    },
    "server_port": 3838,
    "window": {
      "width": 1200,
      "height": 800
    },
    "shutdown_timeout": 10000,
    "log_level": "info",
    "log_dir": "",
    "menu": {
      "enabled": true,
      "template": "default",
      "show_dev_tools": false
    },
    "tray": {
      "enabled": false,
      "minimize_to_tray": true,
      "close_to_tray": false,
      "tooltip": "Demo App"
    }
  }'
  out <- withr::local_tempdir()
  result <- withVisible(write_shinytauri_json(out, demo_vars()))
  path <- result$value
  expect_false(result$visible)
  expect_equal(path, as.character(fs::path(out, "resources", "shinytauri.json")))
  expect_identical(jsonlite::read_json(path), jsonlite::parse_json(expected))
  expect_snapshot(cat(readLines(path), sep = "\n"))
})

test_that("shinytauri.json keeps names with quotes, backslashes, backticks and newlines", {
  name <- "A \"q\" \\ `b`\nc"
  out <- withr::local_tempdir()
  path <- write_shinytauri_json(out, demo_vars(name))
  expect_identical(jsonlite::read_json(path)$app_name, name)
})

# shinytauri.json as the wrapper reads it, for an app with these settings.
written_settings <- function(config = list(), app_name = "Demo App", icon = NULL) {
  vars <- generate_template_variables(
    app_name = app_name, app_slug = "demo-app", app_type = "r-shiny",
    runtime_strategy = "system", icon = icon, backend_module = "native-r",
    brand = NULL, config = config
  )
  path <- write_shinytauri_json(withr::local_tempdir(), vars)
  jsonlite::read_json(path)
}

test_that("shinytauri.json carries the menu, tray and About settings", {
  expect_no_warning(json <- written_settings())
  expect_identical(json$menu, list(enabled = TRUE, template = "default", show_dev_tools = FALSE))
  expect_identical(json$tray$tooltip, "Demo App")
  expect_false(json$tray$enabled)
  expect_true(json$tray$minimize_to_tray)
  expect_false(json$tray$close_to_tray)
  expect_null(json$tray$icon)
  # An empty list would be written as [], which the wrapper cannot read.
  expect_false("about" %in% names(json))

  expect_no_warning(json <- written_settings(list(
    app = list(homepage = "https://example.org/demo", copyright = "Copyright 2026 Jane",
               author = "Jane <jane@example.org>"),
    menu = list(enabled = FALSE, template = "minimal", show_dev_tools = TRUE,
                help_url = "https://example.org/docs"),
    tray = list(enabled = TRUE, minimize_to_tray = FALSE, close_to_tray = TRUE,
                tooltip = "Demo tray")
  )))
  expect_identical(json$menu, list(enabled = FALSE, template = "minimal", show_dev_tools = TRUE,
                                   help_url = "https://example.org/docs"))
  expect_identical(json$tray, list(enabled = TRUE, minimize_to_tray = FALSE, close_to_tray = TRUE,
                                   tooltip = "Demo tray"))
  expect_identical(json$about, list(author = "Jane", email = "jane@example.org",
                                    homepage = "https://example.org/demo",
                                    copyright = "Copyright 2026 Jane"))
})

test_that("shinytauri.json keeps menu, tray and About text intact", {
  name <- "A \"q\" \\ `b`\n\u00e9"
  description <- paste0("It's <b>\"\\`\u00e9 ", strrep("x", 287))
  expect_identical(nchar(description), 300L)
  about <- list(description = description, author = "Jane \"J\" O'Hara \\ \u00e9",
                homepage = "https://example.org/it's?a=1&b=\\2",
                copyright = "\u00a9 2026 \"O'Hara\" & <Co>")
  help_url <- "https://example.org/\u00e9?a=\"1\"&b=\\it's"
  expect_no_warning(json <- written_settings(
    list(app = about, menu = list(help_url = help_url)), app_name = name
  ))
  expect_identical(json$app_name, name)
  # The tooltip is one line, the app name's line break included.
  expect_identical(json$tray$tooltip, "A \"q\" \\ `b` \u00e9")
  expect_identical(json$about, about)
  expect_identical(json$menu$help_url, help_url)

  json <- written_settings(list(tray = list(tooltip = "a\nb")))
  expect_identical(json$tray$tooltip, "a b")
})

test_that("a help URL that is not http, https or mailto warns and is left out", {
  bad <- list("file:///etc/passwd", "javascript:x", "example.org/docs",
              c("https://example.org/a", "https://example.org/b"), 3)
  for (url in bad) {
    cnd <- expect_warning(json <- written_settings(list(menu = list(help_url = url))),
                          class = "shinytauri_invalid_help_url")
    expect_null(json$menu$help_url)
  }
  expect_identical(
    cli::ansi_strip(conditionMessage(cnd)),
    "menu.help_url must be an http, https or mailto address; the Help menu leaves out Documentation."
  )
  for (url in c("mailto:help@example.org", "http://example.org", "HTTPS://example.org/docs")) {
    expect_no_warning(json <- written_settings(list(menu = list(help_url = url))))
    expect_identical(json$menu$help_url, url)
  }
  # A blank setting counts as unset.
  expect_no_warning(json <- written_settings(list(menu = list(help_url = ""))))
  expect_null(json$menu$help_url)
})

test_that("an email with header characters leaves out the Email button", {
  for (email in c("a@b.org?cc=x", "a b@c.org", "a@b@c.org", "jane", "a%0Ab@c.org")) {
    cnd <- expect_warning(
      json <- written_settings(list(app = list(author = list(name = "Jane", email = email)))),
      class = "shinytauri_invalid_app_email"
    )
    expect_match(
      cli::ansi_strip(conditionMessage(cnd)),
      paste0("The author's email \"", email, "\" is not a plain address; About leaves out the Email button."),
      fixed = TRUE
    )
    expect_null(json$about$email)
    expect_identical(json$about$author, "Jane")
  }
})

test_that("a tooltip that is not one text warns and takes the app name", {
  for (tooltip in list(list(1, 2), c("a", "b"), TRUE, NA_character_, list())) {
    cnd <- expect_warning(json <- written_settings(list(tray = list(tooltip = tooltip))),
                          class = "shinytauri_invalid_tray_tooltip")
    expect_identical(json$tray$tooltip, "Demo App")
  }
  expect_identical(cli::ansi_strip(conditionMessage(cnd)),
                   "tray.tooltip must be one text; the tray shows the app name.")
  expect_no_warning(json <- written_settings(list(tray = list(tooltip = 2048))))
  expect_identical(json$tray$tooltip, "2048")
})

test_that("a menu template of two texts warns and takes default", {
  two <- list(menu = list(template = c("default", "minimal")))
  expect_warning(config <- validate_config(two), "Invalid menu template")
  expect_identical(config$menu$template, "default")
  # A config passed straight to build_tauri_app() skips validate_config().
  expect_warning(json <- written_settings(two), "Invalid menu template")
  expect_identical(json$menu$template, "default")
  expect_warning(json <- written_settings(list(menu = list(template = list("minimal", 2)))),
                 "Invalid menu template")
  expect_identical(json$menu$template, "default")
})

test_that("shinytauri.json names the tray's icon only when it is a PNG", {
  expect_identical(written_settings(list(tray = list(icon = "b/tray.png")))$tray$icon, "tray.png")
  expect_null(written_settings(list(tray = list(icon = "b/tray.ico")))$tray$icon)
  # Without tray.icon the tray takes the app icon's copy.
  expect_identical(written_settings(icon = "b/Logo.PNG")$tray$icon, "icon.png")
  expect_null(written_settings(icon = "b/logo.icns")$tray$icon)
})

test_that("bad log settings warn with a class and fall back", {
  for (level in c("debug", "info", "warn", "error")) {
    expect_no_warning(r <- check_log_settings(level, "", "mac"))
    expect_identical(r, list(log_level = level, log_dir = ""))
  }
  cnd <- expect_warning(r <- check_log_settings("verbose", "", "mac"),
                        class = "shinytauri_invalid_log_level")
  expect_match(conditionMessage(cnd),
               "must be one of debug, info, warn or error; the app uses info.",
               fixed = TRUE)
  expect_identical(r$log_level, "info")
  expect_warning(r <- check_log_settings(TRUE, "", "mac"),
                 class = "shinytauri_invalid_log_level")
  expect_identical(r$log_level, "info")

  for (dir in list("logs", c("/a", "/b"), 3)) {
    cnd <- expect_warning(r <- check_log_settings("info", dir, "mac"),
                          class = "shinytauri_invalid_log_dir")
    expect_identical(r$log_dir, "")
  }
  expect_match(conditionMessage(cnd), "must be a full path or start with ",
               fixed = TRUE)
  expect_match(conditionMessage(cnd), "; the app uses its default log folder.",
               fixed = TRUE)

  # A folder passes when it passes for one of the target platforms.
  expect_warning(check_log_settings("info", "~\\logs", "mac"),
                 class = "shinytauri_invalid_log_dir")
  expect_no_warning(check_log_settings("info", "~\\logs", "win"))
  expect_warning(check_log_settings("info", "C:\\logs", "mac"),
                 class = "shinytauri_invalid_log_dir")
  expect_no_warning(check_log_settings("info", "C:\\logs", "win"))
  expect_no_warning(r <- check_log_settings("info", "C:\\logs", c("mac", "win")))
  expect_identical(r$log_dir, "C:\\logs")
  for (platform in c("mac", "linux")) {
    expect_no_warning(check_log_settings("info", "/var/log/demo", platform))
  }
  expect_warning(check_log_settings("info", "/var/log/demo", "win"),
                 class = "shinytauri_invalid_log_dir")
  for (platform in c("win", "mac", "linux")) {
    for (dir in c("~/logs", "")) {
      expect_no_warning(r <- check_log_settings("info", dir, platform))
      expect_identical(r$log_dir, dir)
    }
  }
})

test_that("log_keep_days is a whole number of days, false, or left out", {
  keep <- function(value) {
    check_log_settings("info", "", "mac", log_keep_days = value)$log_keep_days
  }
  expect_no_warning({
    expect_null(keep(NULL))
    expect_identical(keep(FALSE), 0L)
    expect_identical(keep(90L), 90L)
    expect_identical(keep(90), 90L)
  })
  for (bad in list(0L, -5, 1.5, TRUE, "30", NA, c(1L, 2L), Inf, 1e12)) {
    cnd <- expect_warning(value <- keep(bad), class = "shinytauri_invalid_log_keep_days")
    expect_identical(value, 0L)
  }
  expect_match(conditionMessage(cnd), "deletes no log files", fixed = TRUE)
})

test_that("log_keep_days goes from _shinytauri.yml to the app", {
  written <- function(line) {
    app <- withr::local_tempdir()
    writeLines(c("logging:", line), file.path(app, "_shinytauri.yml"))
    out <- withr::local_tempdir()
    expect_no_warning(
      process_templates(out, "Demo App", "r-shiny", "system",
                        config = read_config(app), verbose = FALSE)
    )
    jsonlite::read_json(file.path(out, "resources", "shinytauri.json"))
  }
  expect_identical(written("  log_keep_days: 90")$log_keep_days, 90L)
  expect_identical(written("  log_keep_days: false")$log_keep_days, 0L)
  expect_false("log_keep_days" %in% names(written("  log_keep_days: null")))
  expect_false("log_keep_days" %in% names(written("  log_level: info")))
})

test_that("an export for Windows keeps a Windows log folder", {
  vars <- demo_vars()
  vars$log_dir <- "C:/logs"
  out <- withr::local_tempdir()
  expect_no_warning(path <- write_shinytauri_json(out, vars, platform = "win"))
  expect_identical(jsonlite::read_json(path)$log_dir, "C:/logs")
})

test_that("process_templates() judges the log folder for the target platforms", {
  out <- withr::local_tempdir()
  config <- list(app = list(log_dir = "C:/logs"))
  expect_no_warning(process_templates(out, "Demo App", "r-shiny", "system",
                                      config = config, platform = "win",
                                      verbose = FALSE))
  settings <- jsonlite::read_json(file.path(out, "resources", "shinytauri.json"))
  expect_identical(settings$log_dir, "C:/logs")
  expect_warning(
    process_templates(out, "Demo App", "r-shiny", "system", config = config,
                      platform = "linux", verbose = FALSE),
    class = "shinytauri_invalid_log_dir"
  )
  settings <- jsonlite::read_json(file.path(out, "resources", "shinytauri.json"))
  expect_identical(settings$log_dir, "")
})

test_that("a log folder with quotes, backslashes and non-ASCII round-trips", {
  dir <- '/tmp/a "b" \\c é'
  vars <- demo_vars()
  vars$log_dir <- dir
  path <- write_shinytauri_json(withr::local_tempdir(), vars, platform = "linux")
  expect_identical(jsonlite::read_json(path)$log_dir, dir)
})

test_that("shinytauri.json gets a whole-number port from a validated config", {
  # The wrapper reads server_port as u16, so 3838.5 would stop it at start-up.
  expect_warning(
    cfg <- validate_config(merge_config_deep(
      default_config(), list(server = list(port = 3838.5))
    )),
    class = "shinytauri_invalid_server_port"
  )
  vars <- generate_template_variables(
    app_name = "Demo App", app_slug = "demo-app", app_type = "r-shiny",
    runtime_strategy = "system", icon = NULL, backend_module = "native-r",
    brand = NULL, config = cfg
  )
  path <- write_shinytauri_json(withr::local_tempdir(), vars)
  expect_identical(jsonlite::read_json(path)$server_port, 3838L)
})

test_that("process_templates writes the shell page, the bridge, the settings and the assets", {
  out <- withr::local_tempdir()
  fs::dir_create(fs::path(out, "resources", "app"))
  writeLines(c("color:", "  primary: \"#ff0000\""),
             fs::path(out, "resources", "app", "_brand.yml"))
  icon <- local_png_icon(1024)
  splash <- local_png_icon(512)

  process_templates(out, "Demo App", "r-shiny", "system", icon = icon,
                    config = list(splash = list(image = splash),
                                  tray = list(enabled = TRUE)),
                    verbose = FALSE)

  expect_match(paste(readLines(file.path(out, "ui", "lifecycle.html")), collapse = "\n"),
               "#ff0000", fixed = TRUE)
  expect_true(file.exists(file.path(out, "ui", "bridge.js")))
  settings <- jsonlite::read_json(file.path(out, "resources", "shinytauri.json"))
  expect_equal(settings$backend, "native-r")
  expect_identical(
    unname(tools::md5sum(file.path(out, "resources", "assets", "icon.png"))),
    unname(tools::md5sum(icon))
  )
  expect_identical(
    unname(tools::md5sum(file.path(out, "ui", "assets", "splash-image.png"))),
    unname(tools::md5sum(splash))
  )
})
