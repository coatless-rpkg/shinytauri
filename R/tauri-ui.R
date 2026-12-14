#' Write the shell pages into a generated Tauri project
#'
#' Renders the `lifecycle.html` template with the template variables into
#' `<output_dir>/ui/lifecycle.html`, written as UTF-8, and copies `bridge.js`
#' and the Resource Usage window's `usage.html` unchanged beside it. For a
#' suite (`vars$is_multi_app` is `TRUE`) it also renders `launcher.html`
#' there. The `ui/` folder is the project's `frontendDist`. The pages load
#' `bridge.js` with a script tag, so only the shell pages get the bridge to
#' the wrapper, never the app's own page.
#'
#' @param output_dir Character. The generated Tauri project directory.
#' @param vars Named list from [generate_template_variables()].
#' @return Invisibly, the paths of the rendered `lifecycle.html`, of
#'   `bridge.js`, of `usage.html` and, for a suite, of the rendered
#'   `launcher.html`.
#' @keywords internal
write_shell_pages <- function(output_dir, vars) {
  ui_dir <- fs::path(output_dir, "ui")
  fs::dir_create(ui_dir)

  page <- render_shell_page(ui_dir, "lifecycle.html", vars)

  # These two take nothing from the app's settings.
  copied <- c("bridge.js", "usage.html")
  fs::file_copy(
    system.file("tauri", "ui", copied, package = "shinytauri", mustWork = TRUE),
    fs::path(ui_dir, copied),
    overwrite = TRUE
  )

  paths <- c(page, fs::path(ui_dir, copied))
  if (isTRUE(vars$is_multi_app)) {
    paths <- c(paths, render_shell_page(ui_dir, "launcher.html", vars))
  }
  invisible(as.character(paths))
}

#' Render one shell page template into `ui/`
#'
#' Renders the template with whisker and writes the page as UTF-8 with LF
#' line endings on every OS.
#'
#' @param ui_dir Character. The project's `ui/` folder.
#' @param name Character. The template's file name under `inst/tauri/ui`,
#'   which the rendered page keeps.
#' @param vars Named list from [generate_template_variables()].
#' @return The path of the rendered page.
#' @keywords internal
render_shell_page <- function(ui_dir, name, vars) {
  template_path <- system.file(
    "tauri", "ui", name, package = "shinytauri", mustWork = TRUE
  )
  template <- paste(
    readLines(template_path, warn = FALSE, encoding = "UTF-8"),
    collapse = "\n"
  )
  rendered <- enc2utf8(whisker::whisker.render(template, vars))
  page <- fs::path(ui_dir, name)
  # A binary connection keeps the bytes as UTF-8 and the line endings as LF
  # on every OS.
  con <- file(page, open = "wb")
  on.exit(close(con), add = TRUE)
  writeLines(rendered, con, useBytes = TRUE)
  page
}
