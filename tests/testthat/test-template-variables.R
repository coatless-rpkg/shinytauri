# --- Help menu ---

test_that("has_help_url is TRUE only for a non-empty help_url", {
  has_help_url <- function(help_url) {
    generate_template_variables(
      app_name = "Test App", app_slug = "test-app", app_type = "r-shiny",
      runtime_strategy = "shinylive", icon = NULL,
      backend_module = "shinylive", brand = NULL,
      config = list(menu = list(help_url = help_url))
    )$has_help_url
  }
  expect_false(has_help_url(NULL))
  expect_false(has_help_url(""))
  expect_true(has_help_url("https://docs.example.com"))
})

# --- Backend config ---

test_that("generate_template_variables returns the backend config as a list and as JSON", {
  config <- list(lifecycle = list(startup_timeout = 60000L, prompt_before_install = TRUE))
  vars <- generate_template_variables(
    app_name = "Test App", app_slug = "test-app", app_type = "r-shiny",
    runtime_strategy = "system", icon = NULL, backend_module = "native-r",
    brand = NULL, config = config
  )
  expected <- list(
    runtime_strategy = "system", app_type = "r-shiny", app_slug = "test-app",
    prompt_before_install = TRUE, prompt_runtime_version = FALSE,
    startup_timeout = 60000L
  )
  expect_identical(vars$backend_config, expected)
  expect_identical(backend_config("system", "r-shiny", "test-app", config), expected)
  expect_identical(
    jsonlite::fromJSON(vars$backend_config_json, simplifyVector = FALSE),
    expected
  )
})

# The variables of a shinylive suite whose one app `box` is served as `serve`,
# with the suite's container settings set.
suite_variables <- function(serve) {
  generate_template_variables(
    app_name = "Suite", app_slug = "suite", app_type = "r-shiny",
    runtime_strategy = "shinylive", icon = NULL, backend_module = "shinylive",
    brand = NULL,
    config = list(container = list(engine = "podman", image = "rocker/shiny")),
    is_multi_app = TRUE,
    apps_manifest = list(list(id = "box", serve = serve))
  )
}

test_that("a suite with a container app carries the container keys", {
  vars <- suite_variables(list(kind = "container", path = "src/apps/box"))

  expect_equal(vars$backend_config$container_engine, "podman")
  expect_equal(vars$backend_config$container_image, "rocker/shiny")
})

test_that("a suite without container apps has no container keys", {
  vars <- suite_variables(list(kind = "native", path = "src/apps/box",
                               runtime_strategy = "system"))

  expect_false("container_engine" %in% names(vars$backend_config))
})

test_that("the lifecycle page has two inline scripts and the launcher one", {
  # The startup page sets its app's colours in a script of its own, in
  # <head>, before the body's script.
  out <- withr::local_tempdir()
  write_shell_pages(out, suite_variables(list(kind = "native", path = "src/apps/box",
                                              runtime_strategy = "system")))
  count <- function(text, marker) {
    lengths(regmatches(text, gregexpr(marker, text, fixed = TRUE)))
  }
  for (page in c("lifecycle.html", "launcher.html")) {
    text <- paste(readLines(file.path(out, "ui", page), warn = FALSE, encoding = "UTF-8"),
                  collapse = "\n")
    expect_identical(count(text, "<script>"), if (page == "lifecycle.html") 2L else 1L,
                     info = page)
    expect_identical(count(text, '<script src="bridge.js"></script>'), 1L, info = page)
  }
})

test_that("is_nonempty_string accepts only a single non-empty string", {
  expect_true(is_nonempty_string("x"))
  expect_false(is_nonempty_string(NULL))
  expect_false(is_nonempty_string(""))
  expect_false(is_nonempty_string(NA_character_))
  expect_false(is_nonempty_string(c("a", "b")))
  expect_false(is_nonempty_string(1))
})

# --- JavaScript string escaping ---

test_that("js_str escapes backslashes before single quotes", {
  expect_identical(js_str("Bob's"), "Bob\\'s")
  expect_identical(js_str("C:\\new"), "C:\\\\new")
  # A backslash in front of a quote must not cancel the quote's escape.
  expect_identical(js_str("a\\'b"), "a\\\\\\'b")
  # Double quotes and ampersands pass through untouched.
  expect_identical(js_str("R&D \"Lab\""), "R&D \"Lab\"")
})

test_that("js_str output cannot end or disturb an HTML script block", {
  expect_identical(
    js_str("</script><!--<SCRIPT>"),
    "\\u003C/script>\\u003C!--\\u003CSCRIPT>"
  )
})

test_that("js_str keeps line terminators out of the literal", {
  expect_identical(js_str("one\ntwo\rthree"), "one two three")
  expect_identical(js_str("a\u2028b\u2029c"), "a\\u2028b\\u2029c")
})

test_that("js_str returns NULL for NULL and coerces scalars", {
  expect_null(js_str(NULL))
  expect_identical(js_str(1.5), "1.5")
  expect_identical(js_str(TRUE), "TRUE")
  expect_identical(js_str(c("a'", "b")), c("a\\'", "b"))
})

test_that("json_for_script keeps JSON valid and inert inside a script block", {
  separators <- intToUtf8(c(0x2028, 0x2029), multiple = TRUE)
  x <- list(list(
    name = "a </script><!--<script> b",
    note = paste0("c", separators[1], "d", separators[2], "e")
  ))
  json <- json_for_script(x)
  expect_type(json, "character")
  expect_false(grepl("<", json, fixed = TRUE))
  expect_false(any(vapply(separators, grepl, logical(1), json, fixed = TRUE)))
  expect_true(jsonlite::validate(json))
  expect_identical(jsonlite::fromJSON(json, simplifyVector = FALSE), x)
})

test_that("config strings used in JavaScript literals get escaped *_js entries", {
  vars <- generate_template_variables(
    app_name = "Bob's App", app_slug = "bobs-app", app_type = "r-shiny",
    runtime_strategy = "system", icon = NULL, backend_module = "native-r",
    brand = NULL,
    config = list(
      app = list(version = 2, log_level = "info", log_dir = "C:\\logs"),
      tray = list(icon = "icons/Bob's tray.png"),
      menu = list(help_url = "https://example.org/?a=1&b=it's")
    ),
    is_multi_app = TRUE,
    apps_manifest = list(list(id = "a", name = "<A>", description = "", path = "p", type = "r-shiny"))
  )
  expect_identical(vars$app_name_js, "Bob\\'s App")
  expect_identical(vars$app_version_js, "2")
  # The tray tooltip falls back to the app name.
  expect_identical(vars$tray_tooltip_js, "Bob\\'s App")
  expect_identical(vars$tray_icon_js, "Bob\\'s tray.png")
  expect_identical(vars$help_url_js, "https://example.org/?a=1&b=it\\'s")
  expect_identical(vars$log_dir_js, "C:\\\\logs")
  expect_identical(vars$log_level_js, "info")
  expect_identical(
    vars$apps_json,
    '[{"id":"a","name":"\\u003CA>","description":"","path":"p","type":"r-shiny"}]'
  )
  # The plain entries stay as they are for the HTML templates.
  expect_identical(vars$app_name, "Bob's App")
})

# --- About dialog ---

# App metadata with quotes, backslashes, markup, and a line break, each of
# which would end or change a JavaScript literal if it were not escaped.
about_metadata <- function() {
  list(
    description = "It's a \"test\" \\ with <b>markup</b>\nand a second line",
    author = "Jane O'Hara <jane@example.org>",
    homepage = "https://example.org/it's?a=1&b=2",
    copyright = "Copyright 2026 O'Hara & Co \\ Ltd"
  )
}

about_flags <- c(
  "has_app_description", "has_app_author", "has_app_email",
  "has_app_homepage", "has_app_copyright"
)

about_variables <- function(app) {
  generate_template_variables(
    app_name = "Test App", app_slug = "test-app", app_type = "r-shiny",
    runtime_strategy = "system", icon = NULL, backend_module = "native-r",
    brand = NULL, config = list(app = app)
  )
}

test_that("About metadata gets escaped *_js entries and flags", {
  vars <- about_variables(about_metadata())
  expect_identical(vars$app_description_js, js_str(about_metadata()$description))
  expect_identical(vars$app_author_js, "Jane O\\'Hara")
  expect_identical(vars$app_email_js, "jane@example.org")
  expect_identical(vars$app_homepage_js, "https://example.org/it\\'s?a=1&b=2")
  expect_identical(vars$app_copyright_js, "Copyright 2026 O\\'Hara & Co \\\\ Ltd")
  expect_true(all(unlist(vars[about_flags])))
})

test_that("unset or blank About metadata leaves its flag off", {
  expect_false(any(unlist(about_variables(list())[about_flags])))
  blank <- list(description = "", author = "", homepage = "", copyright = "")
  expect_false(any(unlist(about_variables(blank)[about_flags])))
})

test_that("About metadata gets raw entries, NULL when unset", {
  fields <- c("about_description", "about_author", "about_email", "about_homepage",
              "about_copyright")
  vars <- about_variables(about_metadata())
  expect_identical(
    vars[fields],
    list(about_description = "It's a \"test\" \\ with <b>markup</b> and a second line",
         about_author = "Jane O'Hara", about_email = "jane@example.org",
         about_homepage = "https://example.org/it's?a=1&b=2",
         about_copyright = "Copyright 2026 O'Hara & Co \\ Ltd")
  )
  expect_true(all(vapply(about_variables(list())[fields], is.null, logical(1))))
  expect_true(all(fields %in% names(about_variables(list()))))
})

# --- System tray icon ---

# An empty app icon file called `name`, which lives until `env` exits.
local_icon <- function(name, env = parent.frame()) {
  path <- file.path(withr::local_tempdir(.local_envir = env), name)
  file.create(path)
  path
}

test_that("the tray icon is tray.icon, or else the app icon", {
  tray_vars <- function(tray, icon = NULL) {
    vars <- generate_template_variables(
      app_name = "Test App", app_slug = "test-app", app_type = "r-shiny",
      runtime_strategy = "system", icon = icon, backend_module = "native-r",
      brand = NULL, config = list(tray = tray)
    )
    fields <- c("has_tray_icon", "tray_icon", "tray_icon_js")
    lapply(stats::setNames(nm = fields), function(field) vars[[field]])
  }
  expect_equal(
    tray_vars(list(enabled = TRUE, icon = "/b/Bob's tray.png"), icon = "/b/icon.icns"),
    list(has_tray_icon = TRUE, tray_icon = "Bob's tray.png", tray_icon_js = "Bob\\'s tray.png")
  )
  # copy_brand_assets() copies the app icon to resources/assets/icon.<ext>,
  # with the extension in lower case.
  expect_equal(
    tray_vars(list(enabled = TRUE), icon = "/b/app.icns"),
    list(has_tray_icon = TRUE, tray_icon = "icon.icns", tray_icon_js = "icon.icns")
  )
  expect_equal(
    tray_vars(list(enabled = TRUE), icon = "/b/Logo.PNG"),
    list(has_tray_icon = TRUE, tray_icon = "icon.png", tray_icon_js = "icon.png")
  )
  # A tray.icon named like that copy is copied under another name.
  expect_equal(
    tray_vars(list(enabled = TRUE, icon = "/t/Icon.png"), icon = "/b/Logo.PNG"),
    list(has_tray_icon = TRUE, tray_icon = "tray-Icon.png", tray_icon_js = "tray-Icon.png")
  )
  expect_equal(
    tray_vars(list(enabled = TRUE)),
    list(has_tray_icon = FALSE, tray_icon = NULL, tray_icon_js = NULL)
  )
})

test_that("check_tray_icon reads only PNG files", {
  tray_on <- list(tray = list(enabled = TRUE))
  platforms <- c("mac", "win", "linux")

  # PNG files work everywhere, whatever the case of their extension.
  expect_no_warning(expect_equal(
    check_tray_icon(tray_on, "b/icon.png", platforms), character(0)
  ))
  expect_no_warning(check_tray_icon(tray_on, "b/icon.PNG", platforms))

  # No other format works anywhere: the wrapper decodes only PNG.
  expect_warning(
    ico <- check_tray_icon(tray_on, "b/icon.ico", "win"),
    class = "shinytauri_tray_icon_unsupported"
  )
  expect_equal(ico, "win")
  w <- expect_warning(
    jpg <- check_tray_icon(tray_on, "b/icon.jpg", "mac"),
    class = "shinytauri_tray_icon_unsupported"
  )
  expect_equal(jpg, "mac")
  msg <- cli::ansi_strip(conditionMessage(w))
  expect_match(msg, "app icon", fixed = TRUE)
  expect_match(msg, "icon.jpg", fixed = TRUE)
  expect_match(msg, "Tauri reads tray icons from PNG files only.", fixed = TRUE)
  expect_match(msg, "Set tray.icon to a PNG file", fixed = TRUE)
  expect_warning(
    icns <- check_tray_icon(tray_on, "b/icon.icns", platforms),
    class = "shinytauri_tray_icon_unsupported"
  )
  expect_equal(icns, platforms)

  # tray.icon wins over the app icon, and a warning about it names the key.
  expect_no_warning(check_tray_icon(
    list(tray = list(enabled = TRUE, icon = "b/tray.png")), "b/icon.icns", "mac"
  ))
  w <- expect_warning(
    check_tray_icon(list(tray = list(enabled = TRUE, icon = "b/tray.ico")), "b/icon.png", "linux"),
    class = "shinytauri_tray_icon_unsupported"
  )
  expect_match(cli::ansi_strip(conditionMessage(w)), "tray.icon file", fixed = TRUE)

  # Nothing to check when the tray is off or has no file to show.
  expect_no_warning(check_tray_icon(list(tray = list(enabled = FALSE)), "b/icon.icns", "mac"))
  expect_no_warning(check_tray_icon(list(), "b/icon.icns", "mac"))
  expect_no_warning(check_tray_icon(tray_on, NULL, "mac"))
})

test_that("process_templates() checks the tray icon for the target platforms", {
  out <- withr::local_tempdir()
  config <- list(tray = list(enabled = TRUE))
  expect_no_warning(process_templates(out, "Test App", "r-shiny", "system",
                                      icon = local_icon("icon.png"),
                                      config = config, platform = "win", verbose = FALSE))
  expect_warning(
    process_templates(out, "Test App", "r-shiny", "system", icon = local_icon("icon.ico"),
                      config = config, platform = "win", verbose = FALSE),
    "win", class = "shinytauri_tray_icon_unsupported"
  )
})

test_that("theme_css_vars writes one custom property per entry", {
  expect_identical(
    theme_css_vars(list(background = "#222222", on_primary = "#ffffff")),
    "--se-background: #222222;\n--se-on-primary: #ffffff;"
  )
})
