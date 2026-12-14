#' The app name as Tauri's product name
#'
#' Tauri names the app bundle, the installers and the Windows install folder
#' after `productName`, so it must work as a file name: Tauri's config schema
#' rejects `/ : * ? " < > |`, and a backslash would split a Windows path. A
#' straight apostrophe breaks the Windows installer's script in Tauri 2.13.0.
#' So the name gets typographic quotes from [smart_quotes()] and apostrophes,
#' loses the other characters, and has its whitespace squished. A name with
#' nothing left becomes the slug. The same rules apply on every system, and
#' must stay: installed apps are found by their product name.
#'
#' @param app_name Character string. The display name.
#' @param app_slug Character string. The app slug, used when nothing of the
#'   name is left.
#' @return Character string. Warns once, with class
#'   `shinytauri_product_name_changed`, when it differs from `app_name`.
#' @keywords internal
tauri_product_name <- function(app_name, app_slug) {
  name <- gsub("'", "\u2019", smart_quotes(app_name), fixed = TRUE)
  name <- gsub("[/\\\\:*?<>|]", "", name, perl = TRUE)
  name <- trimws(gsub("\\s+", " ", name, perl = TRUE))
  emptied <- !nzchar(name)
  if (emptied) {
    name <- app_slug
  }
  if (!identical(name, app_name)) {
    cli::cli_warn(c(
      "The app name {.val {app_name}} becomes the Tauri product name {.val {name}}.",
      "i" = "Tauri names the app and its installers after the product name, so straight quotes and apostrophes become typographic ones, {.code / \\ : * ? < > |} are removed, and runs of whitespace become one space.",
      "i" = if (emptied) "Nothing of the name was left, so the slug is used instead.",
      "i" = "Choose a name without these characters to keep it as written."
    ), class = "shinytauri_product_name_changed")
  }
  name
}

#' The app version as Tauri reads it
#'
#' Tauri needs a semantic version, `major.minor.patch` with an optional
#' prerelease and build. One or two numbers, such as `"1"` or `"1.2"`, are
#' padded with zeros to three parts.
#'
#' The check follows the semver crate Tauri reads the version with, so a
#' version it would refuse stops here, before the CLI runs:
#' * `major`, `minor` and `patch` have no leading zero and at most 19 digits,
#'   so each fits in a 64-bit unsigned integer.
#' * The prerelease and the build are parts separated by single dots, each
#'   part made of letters, digits and hyphens.
#' * A prerelease part made only of digits has no leading zero.
#'
#' @param version Character string. The `app.version` setting.
#' @return Character string, such as `"1.0.0"`. Stops with class
#'   `shinytauri_invalid_app_version` for anything else.
#' @keywords internal
tauri_app_version <- function(version) {
  number <- "(0|[1-9][0-9]{0,18})"
  pre_part <- "(0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)"
  build_part <- "[0-9A-Za-z-]+"
  short <- paste0("^", number, "(\\.", number, "){0,2}$")
  semver <- paste0(
    "^", number, "\\.", number, "\\.", number,
    "(-", pre_part, "(\\.", pre_part, ")*)?",
    "(\\+", build_part, "(\\.", build_part, ")*)?$"
  )
  if (is_nonempty_string(version) && grepl(short, version)) {
    parts <- strsplit(version, ".", fixed = TRUE)[[1]]
    return(paste(c(parts, rep("0", 3L - length(parts))), collapse = "."))
  }
  if (is_nonempty_string(version) && grepl(semver, version)) {
    return(version)
  }
  cli::cli_abort(c(
    "Invalid {.field app.version}: {.val {version}}",
    "i" = "Use one to three numbers without leading zeros, such as {.val 1.0.0}, optionally followed by a prerelease such as {.val 1.0.0-beta.1}.",
    "i" = "Separate prerelease and build parts with single dots, and write a prerelease part made only of digits without a leading zero."
  ), class = "shinytauri_invalid_app_version")
}

#' The app identifier as Tauri reads it
#'
#' `installer.app_id`, or `com.shinytauri.<slug>` when it is unset. Tauri's
#' CLI refuses an identifier that holds anything but letters, digits,
#' hyphens and periods, and the template's own `com.tauri.dev`, so both stop
#' here, before the CLI runs.
#'
#' @param config List. The effective configuration.
#' @param app_slug Character string. The app slug.
#' @return Character string. Stops with class `shinytauri_invalid_app_id`
#'   when Tauri would refuse the identifier.
#' @keywords internal
tauri_identifier <- function(config, app_slug) {
  identifier <- config$installer$app_id %||% paste0("com.shinytauri.", app_slug)
  if (!is_nonempty_string(identifier) || !grepl("^[A-Za-z0-9.-]+$", identifier) ||
      identical(identifier, "com.tauri.dev")) {
    cli::cli_abort(c(
      "Tauri does not accept the app identifier {.val {identifier}}",
      "i" = "An identifier holds only letters, digits, hyphens and periods, such as {.val com.example.my-app}, and cannot be {.val com.tauri.dev}.",
      "i" = "Set {.field installer.app_id} in {.file {CONFIG_FILENAME}} to such an identifier."
    ), class = "shinytauri_invalid_app_id")
  }
  identifier
}

#' The identity Tauri gives an app
#'
#' The values both [build_tauri_app()] and [build_multi_app()] hand to the
#' project, computed once and checked before anything is written: the Tauri
#' version from [resolve_tauri_build_version()], the slug (`app.slug`, else
#' the slug of `app_name`), and the identifier, version and product name
#' that [tauri_identifier()], [tauri_app_version()] and [tauri_product_name()]
#' give.
#'
#' @param config List. The effective configuration, or `NULL`.
#' @param app_name Character string. The display name.
#' @return A list with `tauri_version`, `app_slug`, `identifier`, `version`
#'   and `product_name`. Stops as those functions stop.
#' @keywords internal
tauri_identity <- function(config, app_name) {
  tauri_version <- resolve_tauri_build_version(config)
  app_slug <- config$app$slug %||% slugify(app_name)
  list(
    tauri_version = tauri_version,
    app_slug = app_slug,
    identifier = tauri_identifier(config, app_slug),
    version = tauri_app_version(config$app$version %||% SHINYTAURI_DEFAULTS$app_version),
    product_name = tauri_product_name(app_name, app_slug)
  )
}
