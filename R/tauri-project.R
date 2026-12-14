#' Set up the generated Tauri project
#'
#' Copies the wrapper's source into `<output_dir>/src-tauri/`: `build.rs`,
#' `Info.plist` and `entitlements.plist` for macOS, `src/`, `capabilities/` and
#' the default `icons/`, from the crate in `inst/tauri/wrapper`. Nothing else in that folder is copied. The build
#' writes `tauri.conf.json` and `Cargo.toml` for each app and copies
#' `Cargo.lock` only for the pinned Tauri version. The build output
#' (`target/`, `gen/`, `permissions/`), `examples/` and `tests/` serve only
#' the crate's own checks. Also creates the project's `ui/` and `resources/`
#' folders.
#'
#' @param output_dir Character. The generated Tauri project directory.
#' @param verbose Logical. Whether to show progress.
#' @return `output_dir`, invisibly.
#' @keywords internal
setup_tauri_project <- function(output_dir, verbose = TRUE) {
  if (verbose) cli::cli_alert_info("Setting up the Tauri project...")

  wrapper <- system.file("tauri", "wrapper", package = "shinytauri", mustWork = TRUE)
  src_tauri <- fs::path(output_dir, "src-tauri")
  fs::dir_create(src_tauri)
  files <- c("build.rs", "Info.plist", "entitlements.plist")
  fs::file_copy(fs::path(wrapper, files), fs::path(src_tauri, files), overwrite = TRUE)
  for (folder in c("src", "capabilities", "icons")) {
    copy_dir_contents(fs::path(wrapper, folder), fs::path(src_tauri, folder))
  }
  fs::dir_create(fs::path(output_dir, c("ui", "resources")))

  if (verbose) cli::cli_alert_success("Set up the Tauri project")
  invisible(output_dir)
}

#' Copy the app into the generated Tauri project
#'
#' Copies the contents of `app_dir` into `<output_dir>/resources/app`.
#' [copy_dir_contents()] copies with `file.copy(recursive = TRUE)`, which
#' copies a symlinked folder, at any depth, as a real folder. That matters
#' here, because Tauri's resource copying leaves out symlinked folders without
#' a message.
#'
#' Then checks that the app arrived: a shinylive site needs `index.html`, an
#' R Shiny app one of `app.R`, `server.R` or `ui.R`, and a Python Shiny app
#' `app.py`.
#'
#' @param app_dir Character. The app directory, or the shinylive site for the
#'   `"shinylive"` strategy.
#' @param output_dir Character. The generated Tauri project directory.
#' @param app_type Character. `"r-shiny"` or `"py-shiny"`.
#' @param runtime_strategy Character. The resolved runtime strategy, or
#'   `NULL`.
#' @param verbose Logical. Whether to show progress.
#' @return The path of the copy, invisibly. Stops with class
#'   `shinytauri_shinylive_site_missing` or `shinytauri_app_entry_missing`
#'   when the site or the entry file is missing.
#' @keywords internal
copy_app_files <- function(app_dir, output_dir, app_type,
                           runtime_strategy = NULL, verbose = TRUE) {
  if (verbose) cli::cli_alert_info("Copying application files...")

  dest <- fs::path(output_dir, "resources", "app")
  copy_dir_contents(app_dir, dest)

  if (identical(runtime_strategy, "shinylive")) {
    if (!fs::file_exists(fs::path(dest, "index.html"))) {
      cli::cli_abort(c(
        "The shinylive site in {.path {app_dir}} has no {.file index.html}.",
        "i" = "Pass the folder that shinylive's export wrote, with {.file index.html} at its top."
      ), class = "shinytauri_shinylive_site_missing")
    }
  } else {
    entry_files <- switch(app_type,
      "r-shiny" = c("app.R", "server.R", "ui.R"),
      "py-shiny" = "app.py",
      NULL
    )
    if (!is.null(entry_files) && !any(fs::file_exists(fs::path(dest, entry_files)))) {
      cli::cli_abort(c(
        "The app in {.path {app_dir}} has no Shiny entry file.",
        "i" = "Add {.or {.file {entry_files}}} at the top of the app directory."
      ), class = "shinytauri_app_entry_missing")
    }
  }

  if (verbose) cli::cli_alert_success("Copied application files")
  invisible(as.character(dest))
}

#' Write the app's settings for the wrapper
#'
#' Writes `<output_dir>/resources/shinytauri.json`, which the wrapper reads at
#' start-up: the app's name, slug and version, the backend and its settings,
#' the server port, the window size, the shutdown timeout, the log settings,
#' which [check_log_settings()] checks first, and the menu, tray and About
#' settings from [check_shell_settings()]. An app with no About text gets no
#' `about` member, and one without updates no `updates` member, which is what
#' keeps its updater off. The version is the one Tauri reads (see
#' [tauri_app_version()]). Creates the `resources/` folder when it is missing.
#'
#' @param output_dir Character. The generated Tauri project directory.
#' @param vars Named list from [generate_template_variables()].
#' @param platform Character vector of the target platforms (`"win"`,
#'   `"mac"`, `"linux"`) the log folder is judged for, or `NULL` for the
#'   current one.
#' @return The path of the file, invisibly.
#' @keywords internal
write_shinytauri_json <- function(output_dir, vars, platform = NULL) {
  logging <- check_log_settings(vars$log_level, vars$log_dir, platform,
                                log_keep_days = vars$log_keep_days)
  shell <- check_shell_settings(vars)
  settings <- list(
    app_name = vars$app_name,
    app_slug = vars$app_slug,
    app_version = tauri_app_version(vars$app_version),
    backend = vars$backend_module,
    backend_config = vars$backend_config,
    server_port = vars$server_port,
    window = list(width = vars$window_width, height = vars$window_height),
    shutdown_timeout = vars$shutdown_timeout,
    log_level = logging$log_level,
    log_dir = logging$log_dir,
    menu = shell$menu,
    tray = shell$tray
  )
  # The app has its own default, which depends on the log folder.
  settings$log_keep_days <- logging$log_keep_days
  # jsonlite writes an empty list as [], not as an object.
  if (length(shell$about) > 0) settings$about <- shell$about
  if (vars$updates_enabled) {
    settings$updates <- list(
      check_on_startup = isTRUE(vars$check_on_startup),
      auto_download = isTRUE(vars$auto_download),
      auto_install = isTRUE(vars$auto_install)
    )
  }

  resources <- fs::path(output_dir, "resources")
  fs::dir_create(resources)
  path <- fs::path(resources, "shinytauri.json")
  jsonlite::write_json(settings, path, auto_unbox = TRUE, pretty = TRUE,
                       digits = NA)
  invisible(as.character(path))
}

#' Check the log settings written to shinytauri.json
#'
#' `log_level` must be one of `"debug"`, `"info"`, `"warn"` or `"error"`;
#' otherwise this warns with class `shinytauri_invalid_log_level` and gives
#' `"info"`. `log_dir` must be `""` (the app's default log folder), or a
#' full path or a path that starts with `~/` (or `~\` for `"win"`) on at
#' least one of `platform`; otherwise this warns with class
#' `shinytauri_invalid_log_dir` and gives `""`. A full path starts with `/`
#' on `"mac"` and `"linux"`, and on `"win"` with a drive and a separator
#' (`C:\`, `C:/`) or with two separators (`\\server\share`). The app checks
#' the folder again on the system it runs on. `log_keep_days` must be a whole
#' number of days from 1 on, `FALSE` (keep all log files), or `NULL` (the
#' app's own default); otherwise this warns with class
#' `shinytauri_invalid_log_keep_days` and gives 0, which deletes nothing.
#'
#' @param log_level The app's `log_level` setting.
#' @param log_dir The app's `log_dir` setting, `""` when unset.
#' @param platform Character vector of the target platforms (`"win"`,
#'   `"mac"`, `"linux"`), or `NULL` for the current one.
#' @param log_keep_days The app's `log_keep_days` setting.
#' @return `list(log_level = <chr>, log_dir = <chr>)`, and `log_keep_days =
#'   <int>` when it is set, 0 for `FALSE`.
#' @keywords internal
check_log_settings <- function(log_level, log_dir, platform = NULL,
                               log_keep_days = NULL) {
  platform <- platform %||% detect_current_platform()
  if (!(is_single_text(log_level) &&
          log_level %in% c("debug", "info", "warn", "error"))) {
    cli::cli_warn(
      "{.field log_level} must be one of debug, info, warn or error; the app uses info.",
      class = "shinytauri_invalid_log_level"
    )
    log_level <- "info"
  }
  if (!log_dir_passes(log_dir, platform)) {
    cli::cli_warn(
      "{.field log_dir} must be a full path or start with {.path ~/}; the app uses its default log folder.",
      class = "shinytauri_invalid_log_dir"
    )
    log_dir <- ""
  }
  if (isFALSE(log_keep_days)) {
    log_keep_days <- 0L
  } else if (!is.null(log_keep_days)) {
    valid <- is.numeric(log_keep_days) && length(log_keep_days) == 1L &&
      isTRUE(log_keep_days >= 1 && log_keep_days <= .Machine$integer.max &&
               log_keep_days == round(log_keep_days))
    if (!valid) {
      cli::cli_warn(
        "{.field log_keep_days} must be a whole number of days, 1 or more, or false; the app deletes no log files.",
        class = "shinytauri_invalid_log_keep_days"
      )
      log_keep_days <- 0L
    }
    log_keep_days <- as.integer(log_keep_days)
  }
  settings <- list(log_level = log_level, log_dir = log_dir)
  settings$log_keep_days <- log_keep_days
  settings
}

#' Check the menu, tray and About settings written to shinytauri.json
#'
#' Checks the four settings that nothing else checks:
#' * `menu.template`, with [check_menu_template()].
#' * `menu.help_url` must be one text that starts with `http://`, `https://`
#'   or `mailto:`; otherwise this warns with class
#'   `shinytauri_invalid_help_url` and leaves it out. `""` counts as unset.
#' * `tray.tooltip` must be one text or one number; otherwise this warns with
#'   class `shinytauri_invalid_tray_tooltip` and gives the app name. Line
#'   breaks become spaces, in the app name too.
#' * the author's email must hold one `@`, and no whitespace or any of
#'   `?&#%<>`, which could add headers to the `mailto:` link; otherwise this
#'   warns with class `shinytauri_invalid_app_email` and leaves it out.
#'
#' @param vars Named list from [generate_template_variables()].
#' @return `list(menu, tray, about)`, each a list without `NULL` members:
#'   * `menu`: `enabled`, `template`, `show_dev_tools` and `help_url`.
#'   * `tray`: `enabled`, `minimize_to_tray`, `close_to_tray`, `tooltip` and
#'     `icon`, the file name under `resources/assets/`, only for a `.png`.
#'   * `about`: `description`, `author`, `email`, `homepage` and `copyright`.
#'     Empty when none is set.
#' @keywords internal
check_shell_settings <- function(vars) {
  help_url <- vars$help_url
  if (identical(help_url, "")) help_url <- NULL
  if (!is.null(help_url) &&
      !(is_single_text(help_url) &&
          grepl("^(https?://|mailto:)[^[:space:]]", help_url, ignore.case = TRUE))) {
    cli::cli_warn(
      "{.field menu.help_url} must be an http, https or mailto address; the Help menu leaves out Documentation.",
      class = "shinytauri_invalid_help_url"
    )
    help_url <- NULL
  }

  tooltip <- vars$tray_tooltip
  # YAML reads a tooltip such as 2048 as a number.
  if (is.numeric(tooltip) && length(tooltip) == 1L && !is.na(tooltip)) {
    tooltip <- as.character(tooltip)
  }
  if (!is_single_text(tooltip)) {
    cli::cli_warn(
      "{.field tray.tooltip} must be one text; the tray shows the app name.",
      class = "shinytauri_invalid_tray_tooltip"
    )
    tooltip <- vars$app_name
  }

  email <- vars$about_email
  if (!is.null(email) && !grepl("^[^@?&#%<>[:space:]]+@[^@?&#%<>[:space:]]+$", email)) {
    cli::cli_warn(
      "The author's email {.val {email}} is not a plain address; About leaves out the Email button.",
      class = "shinytauri_invalid_app_email"
    )
    email <- NULL
  }

  menu <- list(
    enabled = vars$menu_enabled,
    template = check_menu_template(vars$menu_template),
    show_dev_tools = vars$show_dev_tools,
    help_url = help_url
  )
  tray <- list(
    enabled = vars$tray_enabled,
    minimize_to_tray = vars$minimize_to_tray,
    close_to_tray = vars$close_to_tray,
    tooltip = gsub("[\r\n]", " ", tooltip),
    icon = if (is_png_file(vars$tray_icon)) vars$tray_icon
  )
  about <- list(
    description = vars$about_description,
    author = vars$about_author,
    email = email,
    homepage = vars$about_homepage,
    copyright = vars$about_copyright
  )
  lapply(list(menu = menu, tray = tray, about = about),
         function(section) Filter(Negate(is.null), section))
}

# Whether `path` is one file name with a .png extension, in any case.
is_png_file <- function(path) {
  is_single_text(path) && tolower(tools::file_ext(path)) == "png"
}

# Whether `x` is one string that is not NA.
is_single_text <- function(x) {
  is.character(x) && length(x) == 1L && !is.na(x)
}

# Whether `log_dir` is "" or a folder the app can use on at least one of
# `platform`: a full path, or one that starts with `~/` (or `~\` on "win").
log_dir_passes <- function(log_dir, platform) {
  if (!is_single_text(log_dir)) {
    return(FALSE)
  }
  if (!nzchar(log_dir)) {
    return(TRUE)
  }
  usable <- c(
    win = "^(?:[A-Za-z]:[\\\\/]|[\\\\/]{2}|~[\\\\/])",
    mac = "^~?/",
    linux = "^~?/"
  )
  patterns <- usable[intersect(platform, names(usable))]
  any(vapply(patterns, grepl, logical(1), x = log_dir, perl = TRUE))
}
