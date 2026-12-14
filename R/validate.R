#' Validate that a directory exists
#'
#' @param dir Character path to directory
#' @param name Character descriptive name for error messages
#' @keywords internal
validate_directory_exists <- function(dir, name = "Directory") {
  if (!fs::dir_exists(dir)) {
    cli::cli_abort("{name} does not exist: {.path {dir}}")
  }
}

#' Validate application name
#'
#' The installers are named after the app, so its name has the limit of
#' [file_name_room()].
#'
#' @param app_name Character application name
#' @param field Character. Where the name came from, for the error message:
#'   `"app_name"` for the argument, or `"app.name"` for the config key.
#' @param config List. The effective configuration, for `app.version`.
#' @keywords internal
validate_app_name <- function(app_name, field = "app_name", config = NULL) {
  hint <- if (identical(field, "app.name")) {
    c("i" = "Edit {.field app.name} in {.file _shinytauri.yml}, quoting the name if YAML would read it as something else, as in {.code name: \"Yes\"}.")
  }
  if (!is.character(app_name) || length(app_name) != 1 || is.na(app_name)) {
    cli::cli_abort(c("{.field {field}} must be a single character string", hint))
  }
  if (nchar(app_name) == 0) {
    cli::cli_abort(c("{.field {field}} cannot be empty", hint))
  }
  room <- file_name_room(config)
  # A straight quote becomes a typographic one, see tauri_product_name().
  bytes <- nchar(gsub("['\"]", "\u2019", enc2utf8(app_name)), "bytes")
  if (bytes > room$bytes) {
    cli::cli_abort(c(
      "{.field {field}} is too long ({bytes} bytes)",
      "i" = "Maximum {room$bytes} bytes with version {room$version}: the installers are named after the app, and a file name holds at most 255 bytes on Linux.",
      "i" = "A letter outside ASCII takes two to four bytes.",
      hint
    ))
  }
  # Display names can contain spaces and special characters.
  # The path-safe slug is derived separately via slugify().
}

#' How long the app's name or slug may be
#'
#' The installers are named after the app and the update files after its slug.
#' On Linux a file name holds at most 255 bytes, and an app gets the same limit
#' on every system. The longest name is that of an update file's signature
#' ([update_file_names()]), so this leaves room for the version and that
#' ending.
#'
#' @param config List. The effective configuration, for `app.version`.
#' @return `list(bytes, version)`: the most bytes the name or slug may have,
#'   and the version they go with. Stops with class
#'   `shinytauri_version_too_long` when the version leaves no room.
#' @keywords internal
file_name_room <- function(config = NULL) {
  # An invalid version stops the build elsewhere.
  version <- tryCatch(tauri_app_version(config$app$version %||% SHINYTAURI_DEFAULTS$app_version),
                      error = function(e) SHINYTAURI_DEFAULTS$app_version)
  bytes <- 255L - nchar(paste0("_", version, "_windows-aarch64-setup.exe.sig"))
  if (bytes < 1) {
    cli::cli_abort(c(
      "{.field app.version} is too long ({nchar(version)} characters)",
      "i" = "The installers and update files have it in their names, and a file name holds at most 255 bytes on Linux."
    ), class = "shinytauri_version_too_long")
  }
  list(bytes = bytes, version = version)
}

#' Validate target platform
#'
#' @param platform Character vector of platforms
#' @keywords internal
validate_platform <- function(platform) {
  valid_platforms <- SHINYTAURI_DEFAULTS$valid_platforms
  invalid <- platform[!platform %in% valid_platforms]
  if (length(invalid) > 0) {
    cli::cli_abort(c(
      "Invalid platform(s): {.val {invalid}}",
      "i" = "Must be one of: {.val {valid_platforms}}",
      "i" = "Current platform: {.val {detect_current_platform()}}"
    ))
  }
}

#' Validate target architecture
#'
#' @param arch Character vector of architectures
#' @keywords internal
validate_arch <- function(arch) {
  valid_arch <- SHINYTAURI_DEFAULTS$valid_architectures
  invalid <- arch[!arch %in% valid_arch]
  if (length(invalid) > 0) {
    cli::cli_abort(c(
      "Invalid architecture(s): {.val {invalid}}",
      "i" = "Must be one of: {.val {valid_arch}}",
      "i" = "Current architecture: {.val {detect_current_arch()}}"
    ))
  }
}

#' Validate port number
#'
#' @param port Integer port number
#' @keywords internal
validate_port <- function(port) {
  if (!is.numeric(port) || length(port) != 1 || port < 1 || port > 65535) {
    cli::cli_abort(c(
      "Invalid port number: {.val {port}}",
      "i" = "Port must be a single integer between 1 and 65535",
      "i" = "Default port: {.val {SHINYTAURI_DEFAULTS$server_port}}"
    ))
  }
}

#' Validate build output
#'
#' Checks that `<output_dir>/dist`, searched with its subfolders, holds each
#' bundle the build was asked for, by the name [bundle_pattern()] gives it.
#'
#' @param output_dir Character. The generated Tauri project directory.
#' @param bundles Character vector. The bundles, from [build_bundles()].
#' @return `TRUE`, invisibly. Stops with class
#'   `shinytauri_build_output_missing` when a bundle is missing, naming it.
#' @keywords internal
validate_build_output <- function(output_dir, bundles) {
  dist_dir <- fs::path(output_dir, "dist")
  found <- list.files(dist_dir, recursive = TRUE, include.dirs = TRUE)
  made <- vapply(bundles, function(kind) any(grepl(bundle_pattern(kind), found)),
                 logical(1))
  if (!all(made)) {
    cli::cli_abort(c(
      "The build left no {.val {bundles[!made]}} bundle in {.path {dist_dir}}.",
      "i" = "The Tauri CLI output, shown with {.code verbose = TRUE}, names the bundles it wrote and any it could not."
    ), class = "shinytauri_build_output_missing")
  }
  invisible(TRUE)
}

#' Validate icon file for target platform
#'
#' Checks that the icon file exists and that Tauri can use it the way
#' [write_tauri_icons()] does. Tauri makes the icons for every platform from
#' one PNG; it recommends a square image of at least 1024x1024 pixels, and
#' pads a smaller side when the image is not square. An `.icns` file is used
#' as it is for macOS and an `.ico` file for Windows, so the other platforms
#' keep the default icons. Any other format is not used at all. Each of these
#' warns rather than errors, and the build continues:
#' * a PNG whose shorter side is below 1024 pixels, with class
#'   `shinytauri_icon_too_small`;
#' * a PNG that is not square, with class `shinytauri_icon_not_square`;
#' * an `.icns` or `.ico` file for another target platform, or a file of any
#'   other format, with class `shinytauri_icon_unsupported`.
#'
#' @param icon Character path to icon file.
#' @param platform Character vector of target platforms.
#' @keywords internal
validate_icon <- function(icon, platform = NULL) {
  if (is.null(icon)) return(invisible(NULL))

  if (!file.exists(icon)) {
    cli::cli_abort(c(
      "Icon file not found: {.path {icon}}",
      "i" = "Provide a valid path to an icon file"
    ))
  }

  platform <- platform %||% detect_current_platform()
  # app_check() passes on a platform argument that it reports as invalid.
  platform <- intersect(platform, SHINYTAURI_DEFAULTS$valid_platforms)
  ext <- tolower(tools::file_ext(icon))

  if (ext == "png") {
    dims <- png_dimensions(icon)
    shown <- paste0(dims[["width"]], "x", dims[["height"]])
    if (isTRUE(min(dims) < 1024)) {
      cli::cli_warn(c(
        "The icon {.path {icon}} is {shown} pixels, smaller than the 1024x1024 Tauri recommends.",
        "i" = "Tauri makes every icon size from this image, so the larger ones look blurred.",
        "i" = "Use a PNG of at least 1024x1024 pixels."
      ), class = "shinytauri_icon_too_small")
    }
    if (isTRUE(dims[["width"]] != dims[["height"]])) {
      cli::cli_warn(c(
        "The icon {.path {icon}} is not square: it is {shown} pixels.",
        "i" = "The build pads the shorter side with transparency to make it square.",
        "i" = "Use a square PNG to fill the whole icon."
      ), class = "shinytauri_icon_not_square")
    }
  } else if (ext %in% c("icns", "ico")) {
    serves <- if (ext == "icns") "mac" else "win"
    others <- setdiff(platform, serves)
    if (length(others) > 0) {
      os <- c(mac = "macOS", win = "Windows")[[serves]]
      cli::cli_warn(c(
        "The icon {.path {icon}} is used only for {os}, so the {.val {others}} build{?s} will show the default icon.",
        "i" = "Use a PNG of at least 1024x1024 pixels, from which Tauri makes the icons for every platform."
      ), class = "shinytauri_icon_unsupported")
    }
  } else {
    cli::cli_warn(c(
      "The icon {.path {icon}} is not a PNG, {.file .icns} or {.file .ico} file, so the build uses the default icons.",
      "i" = "Use a PNG of at least 1024x1024 pixels, from which Tauri makes the icons for every platform."
    ), class = "shinytauri_icon_unsupported")
  }

  # Check reasonable file size (icons shouldn't be > 10MB)
  size <- file.info(icon)$size
  if (!is.na(size) && size > 10 * 1024 * 1024) {
    cli::cli_warn(c(
      "Icon file is unusually large ({.val {round(size / 1024 / 1024, 1)}} MB)",
      "i" = "Consider using a smaller icon file"
    ))
  }

  invisible(icon)
}
