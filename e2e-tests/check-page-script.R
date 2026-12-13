# Render the lifecycle page with the default settings, a suite's launcher
# with two apps, and that suite's lifecycle page with each app's theme, and
# write each page's inline scripts to their own file, so CI can run
# `node --check` on them.
#
# Usage, from the package root:
#
#   Rscript e2e-tests/check-page-script.R <lifecycle.js> <launcher.js> <suite-lifecycle.js>

out_js <- commandArgs(trailingOnly = TRUE)
if (length(out_js) != 3L) {
  stop("Usage: Rscript e2e-tests/check-page-script.R <lifecycle.js> ",
       "<launcher.js> <suite-lifecycle.js>", call. = FALSE)
}

pkgload::load_all(quiet = TRUE)
source(file.path("e2e-tests", "smoke-lib.R"))

# The inline scripts of the shell page `page` that `vars` renders, written
# to `out` as UTF-8.
write_page_script <- function(vars, page, out) {
  write_shell_pages(dir <- tempfile(), vars)
  html <- readLines(file.path(dir, "ui", page), warn = FALSE,
                    encoding = "UTF-8")
  unlink(dir, recursive = TRUE)
  # A binary connection keeps the bytes as UTF-8 on every OS.
  con <- file(out, open = "wb")
  writeLines(enc2utf8(inline_scripts(html)), con, useBytes = TRUE)
  close(con)
}

# The values tests/testthat/test-tauri-ui.R renders the lifecycle page
# with; the launcher gets them too.
page_vars <- function(...) {
  generate_template_variables(
    app_name = "Demo App", app_slug = "demo-app", app_type = "r-shiny",
    runtime_strategy = "system", icon = NULL, backend_module = "native-r",
    brand = list(), config = list(), ...
  )
}

# Two apps as a suite's apps-manifest.json lists them: a shinylive app and
# a native one.
apps <- list(
  list(
    id = "app-one", name = "App One", description = "The first app",
    type = "r-shiny", runtime_strategy = "shinylive", icon = NA,
    serve = list(kind = "shinylive", site = "src/shinylive-site",
                 subdir = "app-one")
  ),
  list(
    id = "app-two", name = "App Two", description = "",
    type = "r-shiny", runtime_strategy = "system", icon = NA,
    serve = list(kind = "native", path = "src/apps/app-two",
                 runtime_strategy = "system")
  )
)

# The same apps with the themes the export gives them: a dark brand for
# the first, the default colours for the second.
themed <- apps
themed[[1]]$theme <- shell_theme_vars(
  list(color = list(background = "#1a1a2e", foreground = "#eeeeee",
                    primary = "#e94560")),
  list()
)
themed[[2]]$theme <- shell_theme_vars(NULL, list())

write_page_script(page_vars(), "lifecycle.html", out_js[[1]])
write_page_script(page_vars(is_multi_app = TRUE, apps_manifest = apps),
                  "launcher.html", out_js[[2]])
write_page_script(page_vars(is_multi_app = TRUE, apps_manifest = themed),
                  "lifecycle.html", out_js[[3]])
