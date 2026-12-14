#' Build the Whisker template variable list for the shared shell
#'
#' Constructs the named list passed to `whisker::whisker.render()` when
#' assembling the Tauri project. Kept separate from `process_templates()`
#' so the variable construction is testable independently.
#'
#' [write_shinytauri_json()] writes most of these, such as `backend_config`,
#' to `shinytauri.json` for the wrapper. The others fill the `{{...}}`
#' placeholders in the pages, such as `inst/tauri/ui/lifecycle.html`. Adding a
#' new placeholder requires adding it here.
#'
#' A double mustache HTML-escapes an entry, so it belongs in HTML markup. Text
#' in a page's script comes as JSON from [json_for_script()].
#'
#' The pages' colours and font reach them only as `theme_css` and
#' `launcher_theme_css`, one `--se-<name>: <value>;` line per entry, which
#' each page places unescaped in its `:root` rule. Every value in them is a
#' parsed hex colour, a CSS colour checked by `css_color()`, or a font list
#' checked by `brand_font_stack()`.
#'
#' @param app_name Character. Display name of the app.
#' @param app_slug Character. Path-safe slug derived from app_name.
#' @param app_type Character. `"r-shiny"` or `"py-shiny"`.
#' @param runtime_strategy Character. Resolved runtime strategy.
#' @param icon Character path to icon file, or NULL.
#' @param backend_module Character. The backend from
#'   [resolve_backend_module()], such as `"native-r"`.
#' @param brand List or NULL. Parsed `_brand.yml` contents if present.
#' @param config List. Effective merged configuration.
#' @param is_multi_app Logical.
#' @param apps_manifest List or NULL. Multi-app manifest entries.
#' @return Named list suitable for Whisker rendering.
#' @keywords internal
generate_template_variables <- function(app_name, app_slug, app_type,
                                        runtime_strategy, icon,
                                        backend_module, brand, config,
                                        is_multi_app = FALSE,
                                        apps_manifest = NULL) {
  # A suite's container apps read their settings from the suite's
  # backend_config, whatever the suite's default strategy.
  container <- identical(runtime_strategy, "container") ||
    (is_multi_app && any(vapply(apps_manifest, function(app) {
      identical(app[["serve"]][["kind"]], "container")
    }, logical(1))))
  backend <- backend_config(runtime_strategy, app_type, app_slug, config,
                            container = container)

  # The About dialog shows the app metadata; its Visit Website button opens
  # the homepage, and its Email button writes to the author's email.
  metadata <- app_metadata(config)

  app_version <- config$app$version %||% SHINYTAURI_DEFAULTS$app_version
  tray_tooltip <- config$tray$tooltip %||% app_name
  # copy_brand_assets() copies the app icon to icon_asset_path(), which keeps
  # its extension in lower case (icon.ico, icon.icns or icon.png).
  icon_file <- if (!is.null(icon)) basename(icon_asset_path(icon))
  # The tray shows tray.icon, which copy_brand_assets() copies to
  # assets/<tray_icon_file()>, or else the app icon. The wrapper looks for the
  # name in assets/, so this is only the file name.
  tray_icon <- if (!is.null(config$tray$icon)) {
    tray_icon_file(config$tray$icon, icon)
  } else {
    icon_file
  }
  help_url <- config$menu$help_url %||% ""
  log_level <- config$app$log_level %||% SHINYTAURI_DEFAULTS$logging$log_level
  log_dir <- config$app$log_dir %||% ""
  theme_vars <- shell_theme_vars(brand, config)

  list(
    app_name = app_name,
    app_slug = app_slug,
    app_version = app_version,

    # The app metadata, NULL when unset.
    about_description = metadata$description,
    about_author = metadata$author$name,
    about_email = metadata$author$email,
    about_homepage = metadata$homepage,
    about_copyright = metadata$copyright,
    window_width = config$window$width %||% SHINYTAURI_DEFAULTS$window_width,
    window_height = config$window$height %||% SHINYTAURI_DEFAULTS$window_height,
    server_port = config$server$port %||% SHINYTAURI_DEFAULTS$server_port,
    backend_module = backend_module,
    backend_config = backend,

    # The pages' colours and font, as CSS custom properties: the startup page's
    # from _brand.yml and the splash and preloader settings, the launcher's
    # from _brand.yml alone.
    theme_css = theme_css_vars(theme_vars),
    launcher_theme_css = theme_css_vars(brand_theme(brand)),
    app_name_initial = substr(app_name, 1, 1),

    # Lifecycle
    shutdown_timeout = lifecycle_timeout(config, "shutdown_timeout"),

    # System tray
    tray_enabled = config$tray$enabled %||% SHINYTAURI_DEFAULTS$tray$enabled,
    minimize_to_tray = config$tray$minimize_to_tray %||% SHINYTAURI_DEFAULTS$tray$minimize_to_tray,
    close_to_tray = config$tray$close_to_tray %||% SHINYTAURI_DEFAULTS$tray$close_to_tray,
    tray_tooltip = tray_tooltip,
    tray_icon = tray_icon,

    # Menus
    menu_enabled = config$menu$enabled %||% SHINYTAURI_DEFAULTS$menu$enabled,
    menu_template = config$menu$template %||% SHINYTAURI_DEFAULTS$menu$template,
    show_dev_tools = config$menu$show_dev_tools %||% SHINYTAURI_DEFAULTS$menu$show_dev_tools,
    help_url = help_url,

    # Automatic updates
    updates_enabled = isTRUE(config$updates$enabled),
    check_on_startup = config$updates$check_on_startup %||% SHINYTAURI_DEFAULTS$updates$check_on_startup,
    auto_download = config$updates$auto_download %||% SHINYTAURI_DEFAULTS$updates$auto_download,
    auto_install = config$updates$auto_install %||% SHINYTAURI_DEFAULTS$updates$auto_install,

    # Splash screen
    splash_enabled = config$splash$enabled %||% SHINYTAURI_DEFAULTS$splash$enabled,
    splash_duration = config$splash$duration %||% SHINYTAURI_DEFAULTS$splash$duration,
    splash_text = config$splash$text %||% SHINYTAURI_DEFAULTS$splash$text,
    has_splash_image = !is.null(config$splash$image),
    splash_image = if (!is.null(config$splash$image)) "assets/splash-image.png" else "",

    # Preloader
    preloader_style_spinner = identical(config$preloader$style %||% "spinner", "spinner"),
    preloader_style_dots = identical(config$preloader$style %||% "spinner", "dots"),
    preloader_message = config$preloader$message %||% SHINYTAURI_DEFAULTS$preloader$message,

    # Custom lifecycle HTML
    has_custom_splash = !is.null(config$lifecycle$custom_splash_html),
    custom_splash_html = config$lifecycle$custom_splash_html %||% "",
    has_custom_error = !is.null(config$lifecycle$custom_error_html),
    custom_error_html = config$lifecycle$custom_error_html %||% "",

    # Logging
    log_level = log_level,
    log_dir = log_dir,
    log_keep_days = config$app$log_keep_days,

    # Multi-app
    is_multi_app = is_multi_app,
    apps_json = if (is_multi_app) json_for_script(apps_manifest) else "[]",
    # Each suite app's startup colours by app id, which the startup page picks
    # from by the ?app= in its address.
    app_themes_json = if (is_multi_app) json_for_script(app_themes(apps_manifest)) else "{}"
  )
}

#' The backend's settings
#'
#' The wrapper reads these from `backend_config` in `shinytauri.json`. For the
#' container strategy, and for a suite with a container app, they also hold
#' the image, engine and volume settings from [generate_container_config()],
#' so `_shinytauri.yml` container settings reach the running app.
#'
#' @param runtime_strategy Character. Resolved runtime strategy.
#' @param app_type Character. `"r-shiny"` or `"py-shiny"`.
#' @param app_slug Character. Path-safe slug derived from the app name.
#' @param config List. Effective merged configuration.
#' @param container Logical. Whether to add the container settings. By
#'   default, when the strategy is `"container"`; a suite passes `TRUE` when
#'   any of its apps is a container app.
#' @return Named list without `NULL` members.
#' @keywords internal
backend_config <- function(runtime_strategy, app_type, app_slug, config,
                           container = identical(runtime_strategy, "container")) {
  settings <- list(
    runtime_strategy = runtime_strategy,
    app_type = app_type,
    app_slug = app_slug,
    prompt_before_install = config$lifecycle$prompt_before_install %||%
      SHINYTAURI_DEFAULTS$lifecycle$prompt_before_install,
    prompt_runtime_version = config$lifecycle$prompt_runtime_version %||%
      SHINYTAURI_DEFAULTS$lifecycle$prompt_runtime_version,
    startup_timeout = lifecycle_timeout(config, "startup_timeout")
  )

  if (container) {
    settings <- c(settings, generate_container_config(config, app_type = app_type))
  }

  # Drop NULL entries: jsonlite writes a NULL member as an empty object ({}),
  # which would stand for a setting that is not there (an unset
  # container_image would become {} instead of being absent).
  Filter(Negate(is.null), settings)
}

#' Serialize a value as JSON to inline in a script
#'
#' JSON from [jsonlite::toJSON()] is a valid JavaScript expression, but a
#' string in it that contains `<!--` followed by `<script` can stop the HTML
#' parser from ending the surrounding `<script>` block at its closing tag. This
#' writes every `<` as `\u003C`, and U+2028 and U+2029 as escape sequences,
#' so the JSON stays valid and keeps its value. Templates use it for every
#' JSON value they inline into script code, such as
#' `var apps = {{{apps_json}}};` in `launcher.html`.
#'
#' @param x Value to serialize (with `auto_unbox = TRUE`).
#' @return A single string of JSON.
#' @keywords internal
json_for_script <- function(x) {
  json <- as.character(jsonlite::toJSON(x, auto_unbox = TRUE))
  json <- gsub("<", "\\u003C", json, fixed = TRUE)
  json <- gsub("\u2028", "\\u2028", json, fixed = TRUE)
  gsub("\u2029", "\\u2029", json, fixed = TRUE)
}

#' Test for a single non-empty string
#'
#' `NULL`, `""`, `NA`, and non-character values all count as unset.
#'
#' @param x Value to test.
#' @return `TRUE` or `FALSE`.
#' @keywords internal
is_nonempty_string <- function(x) {
  is.character(x) && length(x) == 1L && !is.na(x) && nzchar(x)
}

# The theme of each app in a suite's manifest, by app id. An app without one
# is left out, and the startup page keeps the suite's colours for it.
app_themes <- function(apps_manifest) {
  themed <- Filter(function(a) !is.null(a$theme), apps_manifest)
  stats::setNames(lapply(themed, `[[`, "theme"), vapply(themed, `[[`, character(1), "id"))
}
