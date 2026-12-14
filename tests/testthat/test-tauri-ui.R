# The shell pages and bridge.js that write_shell_pages() puts in ui/.

# A preloader background that is not a CSS colour, which the colour check
# drops before it can reach the startup page's stylesheet, and
# a suite's app list for launcher.html's inline script. Both hold text that
# can end or confuse an HTML <script> block.
hostile_background <- "url('it's.png') #0f0 & \"x\" </script><!--<script> \\ end"
hostile_apps <- function() {
  list(list(
    id = "app1", name = "Bob's <App>",
    description = paste0(
      "Tom's \"R&D\" </script><!--<script> \\ ", intToUtf8(0x2028), " end"
    ),
    path = "src/apps/app1", type = "r-shiny"
  ))
}

read_utf8 <- function(path) {
  paste(readLines(path, warn = FALSE, encoding = "UTF-8"), collapse = "\n")
}

template_text <- function(page = "lifecycle.html") {
  read_utf8(system.file("tauri", "ui", page, package = "shinytauri"))
}

count_fixed <- function(text, marker) {
  lengths(regmatches(text, gregexpr(marker, text, fixed = TRUE)))
}

shell_vars <- function(config, app_name = "Demo App") {
  generate_template_variables(
    app_name = app_name, app_slug = "demo-app", app_type = "r-shiny",
    runtime_strategy = "system", icon = NULL, backend_module = "native-r",
    brand = list(), config = config
  )
}

# Render the lifecycle page for `config` and return its text.
render <- function(config, app_name = "Demo App") {
  out <- withr::local_tempdir()
  write_shell_pages(out, shell_vars(config, app_name))
  read_utf8(file.path(out, "ui", "lifecycle.html"))
}

# The code of each inline <script> block of a page, in order.
script_blocks <- function(text) {
  blocks <- regmatches(
    text, gregexpr("<script>[\\s\\S]*?</script>", text, perl = TRUE)
  )[[1]]
  gsub("^<script>|</script>$", "", blocks)
}

# The code of the page's last inline <script> block: the body's script in
# lifecycle.html, the only one in launcher.html.
script_of <- function(text) {
  scripts <- script_blocks(text)
  stopifnot(length(scripts) >= 1L)
  scripts[[length(scripts)]]
}

# The code of the one inline <script> block that ends before </head>: the
# startup page's script that sets its app's colours.
head_script_of <- function(text) {
  head <- substr(text, 1, regexpr("</head>", text, fixed = TRUE) - 1)
  scripts <- script_blocks(head)
  stopifnot(length(scripts) == 1L)
  scripts[[1]]
}

test_that("write_shell_pages writes its files into ui/ and returns their paths invisibly", {
  out <- withr::local_tempdir()
  result <- withVisible(write_shell_pages(out, shell_vars(list())))
  expect_false(result$visible)
  expect_equal(
    result$value,
    as.character(fs::path(out, "ui", c("lifecycle.html", "bridge.js", "usage.html")))
  )
  expect_true(all(file.exists(result$value)))
})

test_that("the page is written as UTF-8", {
  name <- "Caf\u00e9 \u5e97"
  out <- withr::local_tempdir()
  write_shell_pages(out, shell_vars(list(), app_name = name))
  path <- file.path(out, "ui", "lifecycle.html")
  text <- rawToChar(readBin(path, "raw", n = file.size(path)))
  Encoding(text) <- "UTF-8"
  expect_true(validUTF8(text))
  expect_match(text, paste0("<title>", name, "</title>"), fixed = TRUE)
})

test_that("the lifecycle page loads bridge.js before its body script and has no meta CSP", {
  page <- render(list())
  expect_equal(lengths(regmatches(page, gregexpr('<script src="bridge.js"></script>', page, fixed = TRUE))), 1L)
  # The first inline script is the head's, which sets the app's colours; the
  # second is the body's, which talks to the wrapper through bridge.js.
  inline <- gregexpr("<script>", page, fixed = TRUE)[[1]]
  expect_length(inline, 2L)
  expect_lt(regexpr('<script src="bridge.js">', page, fixed = TRUE), inline[2])
  expect_lt(regexpr("</script>", page, fixed = TRUE), regexpr("</head>", page, fixed = TRUE))
  expect_false(grepl("Content-Security-Policy", page, fixed = TRUE))
  # Tauri's CSP blocks inline event-handler attributes.
  expect_false(grepl("<[a-zA-Z][^>]*\\son[a-z]+\\s*=", page))
})

test_that("bridge.js is copied unchanged", {
  out <- withr::local_tempdir()
  write_shell_pages(out, shell_vars(list()))
  expect_equal(
    unname(tools::md5sum(file.path(out, "ui", "bridge.js"))),
    unname(tools::md5sum(system.file("tauri", "ui", "bridge.js", package = "shinytauri")))
  )
})

test_that("the page attaches every handler through the guard", {
  # Custom error HTML replaces the elements the error screen's handlers
  # attach to; the page script must still reach onStatus.
  page <- render(list(lifecycle = list(custom_error_html = "<p>Oops</p>")))
  expect_match(page, "<p>Oops</p>", fixed = TRUE)
  expect_false(grepl("getElementById\\([^)]*\\)\\.addEventListener", page))
  expect_match(script_of(page), "window.lifecycle.onStatus", fixed = TRUE)
})

test_that("HTML markup keeps HTML-escaping the app name", {
  page <- render(list(), app_name = "R&D <Lab>")
  expect_match(page, "<title>R&amp;D &lt;Lab&gt;</title>", fixed = TRUE)
})

test_that("a splash or preloader setting that is not a CSS colour warns and is dropped", {
  # These settings go into the startup page's stylesheet.
  expect_warning(
    config <- validate_config(list(preloader = list(background = hostile_background))),
    "preloader.background", fixed = TRUE
  )
  expect_null(config$preloader$background)
  expect_warning(
    text <- validate_config(list(splash = list(text_color = "red; } body { display:none"))),
    "splash.text_color", fixed = TRUE
  )
  expect_identical(text$splash$text_color, "#333333")
  expect_no_warning(kept <- validate_config(list(splash = list(background = "rgb(26, 26, 46)"))))
  expect_identical(kept$splash$background, "rgb(26, 26, 46)")

  # The page gets the default preloader colour and none of the hostile text,
  # whether the config went through validate_config() or not.
  template <- template_text()
  for (settings in list(config, list(preloader = list(background = hostile_background)))) {
    page <- render(settings)
    # A setting must not add anything that ends a script block or changes
    # where the HTML parser ends it.
    for (marker in c("<script", "</script", "<!--")) {
      expect_equal(count_fixed(page, marker), count_fixed(template, marker), info = marker)
    }
    expect_false(grepl("it's.png", page, fixed = TRUE))
    expect_match(page, "--se-preloader-background: #f8fafc;", fixed = TRUE)
  }
})

test_that("the preloader swap uses the theme's colours", {
  page <- render(list())
  s <- script_of(page)
  background <- regexpr("document.body.style.background = 'var(--se-preloader-background)';", s, fixed = TRUE)
  color <- regexpr("document.body.style.color = 'var(--se-foreground)';", s, fixed = TRUE)
  expect_gt(background, 0)
  expect_gt(color, background)
  expect_false(grepl("preloaderBackground", page, fixed = TRUE))
})

test_that("every *_js value sits inside a single-quoted string", {
  # js_str() escapes for single-quoted literals only. Backticks, ${ and
  # double quotes pass through, so a *_js value in a template literal or a
  # double-quoted string would not be safe. Each one must follow an odd
  # number of unescaped single quotes on its line.
  lifecycle <- template_text()
  scripts <- c(
    head_script_of(lifecycle), script_of(lifecycle),
    script_of(template_text("launcher.html"))
  )
  lines <- unlist(strsplit(scripts, "\n", fixed = TRUE))
  sites <- 0L
  for (line in lines) {
    starts <- gregexpr("\\{\\{\\{[^{}]*_js\\}\\}\\}", line, perl = TRUE)[[1]]
    for (start in starts[starts > 0]) {
      sites <- sites + 1L
      before <- gsub("\\\\.", "", substr(line, 1, start - 1), perl = TRUE)
      quotes <- nchar(gsub("[^']", "", before))
      expect_true(quotes %% 2 == 1, info = trimws(line))
    }
  }
  # The page scripts hold no *_js site: colours
  # reach the pages as CSS custom properties. A new *_js value in a page
  # script must change this count.
  expect_identical(sites, 0L)
})

test_that("config strings reach JavaScript only through escaped variables", {
  # A double mustache HTML-escapes but does not JavaScript-escape, so the
  # page scripts may use one only for sections and for the splash duration,
  # which validate_config() checks is a number. Every other value comes
  # through a triple-mustache *_js (js_str()) variable, or is the apps'
  # themes, which json_for_script() writes for a script block.
  src <- template_text()
  scripts <- c(head_script_of(src), script_of(src))
  tags <- unlist(regmatches(scripts, gregexpr("\\{\\{\\{?[^}]+\\}?\\}\\}", scripts)))
  raw <- grep("^\\{\\{\\{", tags, value = TRUE)
  expect_true(all(grepl("_js\\}\\}\\}$", raw) | raw == "{{{app_themes_json}}}"))
  plain <- setdiff(tags, raw)
  expect_true(all(grepl("^\\{\\{([#^/]|splash_duration\\}\\})", plain)))
})

test_that("the splash image is loaded relative to the page", {
  page <- render(list(splash = list(image = "splash.png")))
  expect_match(page, 'src="assets/splash-image.png"', fixed = TRUE)
})

# The code the page script runs for `phase`, from its `case` label to the
# first `break;` after it, so a label that shares a body gets that body.
# Each run of white space becomes one space.
case_of <- function(script, phase) {
  label <- paste0("case '", phase, "':")
  at <- regexpr(label, script, fixed = TRUE)
  stopifnot(at > 0)
  rest <- substring(script, at)
  gsub("\\s+", " ", substr(rest, 1, regexpr("break;", rest, fixed = TRUE) - 1))
}

progress_phases <- c(
  "finding_runtime", "runtime_found", "downloading_runtime",
  "starting_server", "port_conflict", "checking_packages"
)

test_that("the page resets the bar", {
  # A status without a percent of 0 or more puts the bar back to
  # indeterminate, so "Checking R packages..." after "R runtime ready" at
  # 100% does not show a full bar.
  script <- script_of(render(list()))
  expect_match(script, "function setProgress(", fixed = TRUE)
  expect_match(script, "classList.add('progress-bar-indeterminate')", fixed = TRUE)
  for (phase in progress_phases) {
    expect_match(case_of(script, phase), "setProgress(data.percent);", fixed = TRUE, info = phase)
  }
})

test_that("install errors fill the log box", {
  # Install_error shows the output tail as error does, and each error
  # case empties the box when there is no stderr, so an earlier error's
  # output never shows under a later one.
  script <- script_of(render(list()))
  fills <- "getElementById('error-logs').textContent = (data.detail && data.detail.stderr) || '';"
  for (phase in c("install_error", "error", "server_crashed")) {
    expect_match(case_of(script, phase), fills, fixed = TRUE, info = phase)
  }
})

test_that("the page shows the window crash and closing screens", {
  # As upstream (afb9f1e:tests/testthat/test-main-js.R:188-200): a
  # crashed window gets the error state, which has Retry and Quit, and the
  # closing screen gets the shutdown state, which has no buttons.
  page <- render(list())
  script <- script_of(page)
  crashed <- case_of(script, "window_crashed")
  expect_match(crashed, "showState('error');", fixed = TRUE)
  expect_match(crashed, "'The window stopped unexpectedly'", fixed = TRUE)
  expect_match(case_of(script, "shutting_down"), "showState('shutdown');", fixed = TRUE)

  state_of <- function(name) {
    at <- regexpr(paste0('<div id="state-', name, '"'), page, fixed = TRUE)
    stopifnot(at > 0)
    rest <- substring(page, at + 1)
    substr(rest, 1, regexpr('<div id="state-|<script', rest) - 1)
  }
  expect_match(state_of("error"), 'id="btn-retry"', fixed = TRUE)
  expect_match(state_of("error"), 'id="btn-quit"', fixed = TRUE)
  expect_no_match(state_of("shutdown"), "<button", fixed = TRUE)
})

test_that("the page shows the system library command", {
  # The wrapper's command names the right package manager; the apt line
  # is only the fallback for a status without it.
  script <- script_of(render(list()))
  prompt <- case_of(script, "awaiting_install_confirmation")
  expect_match(
    prompt,
    "data.detail.system_deps_command || 'sudo apt install ' + systemDeps.join(' ');",
    fixed = TRUE
  )
  count <- lengths(regmatches(script, gregexpr("'sudo apt install '", script, fixed = TRUE)))
  expect_equal(count, 1L)
})

test_that("the prompt names a maybe package without counting it", {
  # The R wrapper sends `maybe`, such as BiocVersion when the prompt
  # cannot tell whether the library keeps its own; the page names those
  # packages after the count, as a947dca:inst/electron/shared/lifecycle.html
  # does.
  prompt <- case_of(script_of(render(list())), "awaiting_install_confirmation")
  expect_match(prompt, "var maybe = data.detail.maybe || [];", fixed = TRUE)
  expect_match(
    prompt,
    paste0(
      "document.getElementById('deps-message').textContent = ",
      "data.detail.missing.length + ' package(s) need to be installed' + ",
      "(maybe.length > 0 ? ', plus ' + maybe.join(', ') + ",
      "' if the library does not have it' : '') + ':';"
    ),
    fixed = TRUE
  )
})

test_that("error messages keep their line breaks", {
  # A message such as R's last lines keeps its line breaks, and a
  # long path breaks to fit.
  page <- render(list())
  rule <- regmatches(page, regexpr("\\.error-message \\{[^}]*\\}", page))
  expect_length(rule, 1L)
  expect_match(rule, "white-space: pre-wrap; overflow-wrap: anywhere;", fixed = TRUE)
})

# The Resource Usage window's page and its side of bridge.js.

test_that("write_shell_pages writes usage.html, which has no meta CSP and loads bridge.js first", {
  out <- withr::local_tempdir()
  write_shell_pages(out, shell_vars(list()))
  path <- file.path(out, "ui", "usage.html")
  source <- system.file("tauri", "ui", "usage.html", package = "shinytauri")
  expect_equal(unname(tools::md5sum(path)), unname(tools::md5sum(source)))

  page <- read_utf8(path)
  expect_match(page, "<title>Resource Usage</title>", fixed = TRUE)
  expect_false(grepl("Content-Security-Policy", page, fixed = TRUE))
  scripts <- regmatches(page, gregexpr("<script[^>]*>", page))[[1]]
  expect_equal(scripts, c('<script src="bridge.js">', "<script>"))
  # Tauri's CSP blocks inline event-handler attributes.
  expect_false(grepl("\\son[a-z]+=", page))
})

test_that("usage.html only listens for readings", {
  script <- script_of(template_text("usage.html"))
  expect_match(script, "window.usage.onReading(", fixed = TRUE)
  for (absent in c("window.lifecycle", "innerHTML")) {
    expect_no_match(script, absent, fixed = TRUE)
  }
})

test_that("bridge.js offers window.usage over usage_next", {
  bridge <- gsub("\\s+", " ", template_text("bridge.js"))
  expect_match(
    bridge,
    paste(
      "window.usage = Object.freeze({",
      "onReading: function (cb) { follow('usage_next', cb); } });"
    ),
    fixed = TRUE
  )
})

test_that("every command bridge.js follows takes an optional cursor", {
  # follow() sends { after: null } first, which a command with a plain u64
  # would refuse on every call, so its page would never hear anything.
  bridge <- template_text("bridge.js")
  followed <- regmatches(bridge, gregexpr("(?<=[^.\\w]follow\\(')[a-z_]+(?=')", bridge, perl = TRUE))[[1]]
  expect_setequal(followed, c("lifecycle_next", "usage_next"))
  commands <- read_utf8(
    system.file("tauri", "wrapper", "src", "commands.rs", package = "shinytauri")
  )
  for (name in followed) {
    command <- regmatches(
      commands, regexpr(paste0("pub async fn ", name, "\\([^)]*\\)"), commands)
    )
    expect_length(command, 1L)
    expect_match(command, "after: Option<u64>", fixed = TRUE, info = name)
  }
})

# The suite launcher. LH is shinyelectron's launcher page,
# afb9f1e:inst/electron/shared/launcher.html, which launcher.html ports.

demo_apps <- function() {
  list(
    list(
      id = "app-one", name = "App One", description = "The first app",
      type = "r-shiny", runtime_strategy = "system", icon = NA,
      serve = list(kind = "native", path = "src/apps/app-one", runtime_strategy = "system")
    ),
    list(
      id = "app-two", name = "App Two", description = "",
      type = "py-shiny", runtime_strategy = "system", icon = NA,
      serve = list(kind = "native", path = "src/apps/app-two", runtime_strategy = "system")
    )
  )
}

suite_vars <- function(app_name = "Demo Suite", apps = demo_apps()) {
  generate_template_variables(
    app_name = app_name, app_slug = "demo-suite", app_type = "r-shiny",
    runtime_strategy = "system", icon = NULL, backend_module = "native-r",
    brand = list(), config = list(), is_multi_app = TRUE, apps_manifest = apps
  )
}

# Render a suite's shell pages and return the launcher's text.
render_launcher <- function(app_name = "Demo Suite", apps = demo_apps()) {
  out <- withr::local_tempdir()
  write_shell_pages(out, suite_vars(app_name, apps))
  read_utf8(file.path(out, "ui", "launcher.html"))
}

# The page's <style> block.
style_of <- function(text) {
  regmatches(text, regexpr("<style>[\\s\\S]*?</style>", text, perl = TRUE))
}

test_that("a suite gets launcher.html beside the lifecycle page", {
  out <- withr::local_tempdir()
  paths <- write_shell_pages(out, suite_vars())
  expect_equal(
    paths,
    as.character(fs::path(out, "ui", c("lifecycle.html", "bridge.js", "usage.html", "launcher.html")))
  )
  expect_true(file.exists(file.path(out, "ui", "launcher.html")))

  single <- withr::local_tempdir()
  expect_length(write_shell_pages(single, shell_vars(list())), 3L)
  expect_false(file.exists(file.path(single, "ui", "launcher.html")))
})

test_that("the launcher shows the suite's name escaped", {
  page <- render_launcher(app_name = "R&D <Lab>")
  expect_match(page, "<title>R&amp;D &lt;Lab&gt;</title>", fixed = TRUE)
  expect_match(page, "<h1>R&amp;D &lt;Lab&gt;</h1>", fixed = TRUE)
})

test_that("hostile apps stay inside the launcher's script", {
  page <- render_launcher(apps = hostile_apps())
  template <- template_text("launcher.html")
  # An app's name or description must not add anything that ends a script
  # block or changes where the HTML parser ends it.
  for (marker in c("<script", "</script", "<!--")) {
    expect_equal(count_fixed(page, marker), count_fixed(template, marker), info = marker)
  }
  expect_match(page, paste0("var apps = ", json_for_script(hostile_apps()), ";"), fixed = TRUE)
})

test_that("the launcher's script uses escaped variables only", {
  # A double mustache HTML-escapes but does not JavaScript-escape, so the
  # script takes the suite's apps only through apps_json, which
  # json_for_script() writes for a script block.
  script <- script_of(template_text("launcher.html"))
  tags <- regmatches(script, gregexpr("\\{\\{\\{?[^}]+\\}?\\}\\}", script))[[1]]
  expect_equal(tags, "{{{apps_json}}}")
})

test_that("the bridge loads before the launcher's one inline script", {
  page <- render_launcher()
  scripts <- regmatches(page, gregexpr("<script[^>]*>", page))[[1]]
  expect_equal(scripts, c('<script src="bridge.js">', "<script>"))
  expect_equal(count_fixed(page, '<script src="bridge.js"></script>'), 1L)
  expect_false(grepl('http-equiv="Content-Security-Policy"', page, fixed = TRUE))
  # Tauri's CSP blocks inline event-handler attributes.
  expect_false(grepl("\\son[a-z]+=", page))
})

test_that("the launcher can be used from the keyboard", {
  # Each card is a button in a list, so Tab reaches it and Enter or
  # Space opens the app.
  page <- render_launcher()
  for (markup in c('<html lang="en">', "<main>", '<ul class="apps-grid" id="apps-grid">')) {
    expect_match(page, markup, fixed = TRUE, info = markup)
  }
  script <- script_of(page)
  code <- c(
    "createElement('button')", "createElement('span')", "type = 'button'",
    "alt = ''", "addEventListener('error'", "addEventListener('click'"
  )
  for (line in code) {
    expect_match(script, line, fixed = TRUE, info = line)
  }
  expect_false(grepl("createElement('div')", script, fixed = TRUE))
  css <- style_of(page)
  expect_match(
    css, ".app-card:focus-visible { outline: 3px solid var(--se-foreground); outline-offset: 2px; }",
    fixed = TRUE
  )
  expect_match(css, ".app-name, .app-desc { display: block; }", fixed = TRUE)
  # The button fills its grid cell and stacks its contents from the top, as
  # LH's div card does, so the cards of a row keep one height when their
  # descriptions differ. A block button with that height would centre them.
  expect_match(
    css,
    "display: flex;\\s+flex-direction: column;\\s+align-items: flex-start;\\s+width: 100%;\\s+height: 100%;"
  )
})

test_that("the launcher keeps LH's one pick per load and card contents", {
  script <- script_of(render_launcher())
  code <- c(
    "var launching = false;", "if (launching) return;", "launching = true;",
    "window.lifecycle.selectApp(app.id)",
    "app.icon && typeof app.icon === 'string' && app.icon.length > 0",
    "if (app.description)", ".textContent = app.type"
  )
  for (line in code) {
    expect_match(script, line, fixed = TRUE, info = line)
  }
  # The order of a card's parts: the icon, the name, the description, then the type badge.
  appends <- vapply(c("iconSpan", "nameSpan", "descSpan", "typeSpan"), function(part) {
    as.integer(regexpr(paste0("card.appendChild(", part, ");"), script, fixed = TRUE))
  }, integer(1))
  expect_true(all(appends > 0))
  expect_false(is.unsorted(appends, strictly = TRUE))
})

test_that("the launcher keeps shinyelectron's texts and colours", {
  page <- render_launcher()
  expect_match(page, "Select an application to launch", fixed = TRUE)
  expect_match(page, "--se-background: #f8fafc;", fixed = TRUE)
})

test_that("each launcher card takes its app's own primary colour", {
  script <- script_of(render_launcher())
  expect_match(script, "card.style.setProperty('--se-primary', app.theme.primary);", fixed = TRUE)
  expect_match(script, "card.style.setProperty('--se-on-primary', app.theme.on_primary);", fixed = TRUE)
  themed <- regexpr("if (app.theme)", script, fixed = TRUE)
  expect_gt(themed, 0)
  expect_lt(themed, regexpr("card.addEventListener('click'", script, fixed = TRUE))
})

test_that("the launcher ignores the splash and preloader settings", {
  # The launcher's colours come from _brand.yml alone; the splash and
  # preloader settings style the startup page only.
  out <- withr::local_tempdir()
  v <- generate_template_variables(
    app_name = "Demo Suite", app_slug = "demo-suite", app_type = "r-shiny",
    runtime_strategy = "system", icon = NULL, backend_module = "native-r",
    brand = list(),
    config = list(splash = list(background = "#000000"), preloader = list(background = "#000000")),
    is_multi_app = TRUE, apps_manifest = demo_apps()
  )
  write_shell_pages(out, v)
  launcher <- read_utf8(file.path(out, "ui", "launcher.html"))
  expect_match(launcher, "--se-background: #f8fafc;", fixed = TRUE)
  expect_false(grepl("--se-splash-", launcher, fixed = TRUE))
  expect_false(grepl("--se-preloader-", launcher, fixed = TRUE))
  root <- regmatches(launcher, regexpr(":root \\{[^}]*\\}", launcher))
  expect_identical(count_fixed(root, "--se-"), 17L)
  lifecycle <- read_utf8(file.path(out, "ui", "lifecycle.html"))
  expect_match(lifecycle, "--se-preloader-background: #000000;", fixed = TRUE)
})

test_that("a brand's font is named, never fetched", {
  # The pages name the brand's family, which shows where it is
  # installed, and fall back to the system font. Nothing loads a font file.
  local_mocked_bindings(brand_preset_colors = function(preset) {
    list(background = "#222222", foreground = "#ffffff", primary = "#375a7f", font = "Lato")
  })
  brands <- list(
    list(typography = list(
      base = "Lato",
      fonts = list(list(family = "Lato", source = "google", weight = c(400, 700)))
    )),
    list(defaults = list(shiny = list(theme = list(preset = "darkly"))))
  )
  stack <- '--se-font: "Lato", system-ui, -apple-system, BlinkMacSystemFont, sans-serif;'
  for (brand in brands) {
    out <- withr::local_tempdir()
    write_shell_pages(out, generate_template_variables(
      app_name = "Demo Suite", app_slug = "demo-suite", app_type = "r-shiny",
      runtime_strategy = "system", icon = NULL, backend_module = "native-r",
      brand = brand, config = list(), is_multi_app = TRUE,
      apps_manifest = list(list(id = "a", name = "A", type = "r-shiny"))
    ))
    for (page in c("lifecycle.html", "launcher.html")) {
      text <- read_utf8(file.path(out, "ui", page))
      expect_match(text, stack, fixed = TRUE, info = page)
      for (fetch in c("@font-face", "@import", "<link", "url(", "fonts.googleapis")) {
        expect_false(grepl(fetch, text, fixed = TRUE), info = paste(page, fetch))
      }
    }
  }
})
