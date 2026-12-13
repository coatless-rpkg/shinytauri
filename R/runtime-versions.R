#' Resolve the runtime version to use for a build
#'
#' An explicit `dependencies.<runtime>.version` in config wins. For R, unset
#' and the literal `"latest"` both give the newest portable R for the
#' platform, from [r_portable_latest_version()], which falls back to the
#' version in `SHINYTAURI_DEFAULTS$runtime_versions` when the lookup fails.
#' For Python and Tauri, `"latest"` calls the live resolver and unset gives
#' the maintained pin in `SHINYTAURI_DEFAULTS$runtime_versions`.
#'
#' @param runtime One of `"r"`, `"python"`, `"tauri"`.
#' @param config Full app configuration list.
#' @param platform Character string or `NULL`. Target platform of the R
#'   lookup, `NULL` for the build machine. Python and Tauri ignore it.
#' @return Character version string.
#' @keywords internal
resolve_runtime_version <- function(runtime, config, platform = NULL) {
  runtime <- match.arg(runtime, c("r", "python", "tauri"))
  pins <- SHINYTAURI_DEFAULTS$runtime_versions
  configured <- config$dependencies[[runtime]]$version

  if (!is.null(configured) && !identical(configured, "latest")) {
    return(configured)
  }
  if (runtime == "r") {
    return(r_portable_latest_version(platform))
  }
  if (identical(configured, "latest")) {
    return(switch(runtime,
      python   = python_resolve_pbs("latest")$version,
      tauri    = tauri_latest_version()
    ))
  }
  switch(runtime,
    python   = pins$python$version,
    tauri    = pins$tauri
  )
}

#' The User-Agent shinytauri sends to crates.io
#'
#' crates.io answers R's default User-Agent with HTTP 403. It accepts a
#' User-Agent that names the client and says where to find it.
#'
#' @return Character string,
#'   `"shinytauri/<version> (https://github.com/coatless-rpkg/shinytauri)"`.
#' @keywords internal
crates_io_user_agent <- function() {
  paste0("shinytauri/", utils::packageVersion("shinytauri"),
         " (https://github.com/coatless-rpkg/shinytauri)")
}

#' Query the crates.io API
#'
#' Downloads `https://crates.io/api/v1/<path>` with [crates_io_user_agent()]
#' as the User-Agent and parses the JSON it returns. Stops with class
#' `shinytauri_crates_io_failed` when the download fails.
#'
#' @param path Character string. The API path after `api/v1/`, such as
#'   `"crates/tauri?include=default_version"`.
#' @return The parsed JSON, as nested lists
#'   (`jsonlite::fromJSON(simplifyVector = FALSE)`).
#' @keywords internal
crates_io_json <- function(path) {
  url <- paste0("https://crates.io/api/v1/", path)
  tmp <- tempfile(fileext = ".json")
  on.exit(unlink(tmp), add = TRUE)
  fix <- "Check your internet connection or set {.field dependencies.tauri.version} to a specific version"
  status <- tryCatch(
    utils::download.file(url, tmp, quiet = TRUE,
                         headers = c("User-Agent" = crates_io_user_agent())),
    error = function(e) {
      cli::cli_abort(c(
        "Failed to query crates.io",
        "x" = "{conditionMessage(e)}",
        "i" = fix
      ), class = "shinytauri_crates_io_failed")
    }
  )
  if (!identical(status, 0L)) {
    cli::cli_abort(c(
      "Failed to query crates.io",
      "x" = "The download returned status {status}",
      "i" = fix
    ), class = "shinytauri_crates_io_failed")
  }
  jsonlite::fromJSON(tmp, simplifyVector = FALSE)
}

#' Look up the newest release of a Tauri crate on crates.io
#'
#' Reads the crate's `default_version` from crates.io: its newest version
#' that is neither yanked nor a prerelease. Used when
#' `dependencies.tauri.version` is `"latest"`, and by
#' [tauri_support_problem()]. Stops with class `shinytauri_crates_io_failed`
#' when crates.io cannot be reached or gives no `default_version`.
#'
#' @param crate Character string. The crate's name, such as `"tauri"` or
#'   `"tauri-cli"`.
#' @return Character version string (e.g. `"2.13.0"`).
#' @keywords internal
tauri_latest_version <- function(crate = "tauri") {
  version <- crates_io_json(paste0("crates/", crate, "?include=default_version"))$crate$default_version
  if (!is_nonempty_string(version)) {
    cli::cli_abort(c(
      "crates.io gave no newest version for the {.pkg {crate}} crate",
      "i" = "Try again later, or set {.field dependencies.tauri.version} to a specific version"
    ), class = "shinytauri_crates_io_failed")
  }
  version
}

#' Resolve the Tauri version a build uses
#'
#' Takes `dependencies.tauri.version`, or the pin in
#' `SHINYTAURI_DEFAULTS$runtime_versions$tauri` when it is unset; `"latest"`
#' asks crates.io with [tauri_latest_version()]. The version must be a full
#' `major.minor.patch` Tauri 2 version, no older than [TAURI_MIN_VERSION]:
#' the wrapper is written and tested for that release. The Tauri CLI is
#' always `SHINYTAURI_DEFAULTS$tauri_toolchain$cli`, so a crate with a later
#' minor version than the CLI's warns.
#'
#' @param config Full app configuration list.
#' @return Character version string, such as `"2.13.0"`. Stops with class
#'   `shinytauri_crates_io_failed` when the `"latest"` lookup fails,
#'   `shinytauri_tauri_major_unsupported` for a version outside Tauri 2,
#'   `shinytauri_invalid_tauri_version` for one that is not
#'   `major.minor.patch`, and `shinytauri_tauri_too_old` for one below
#'   [TAURI_MIN_VERSION]. Warns with class `shinytauri_tauri_cli_older` when
#'   the version's minor is above the CLI's.
#' @keywords internal
resolve_tauri_build_version <- function(config) {
  pin <- SHINYTAURI_DEFAULTS$runtime_versions$tauri
  cli_version <- SHINYTAURI_DEFAULTS$tauri_toolchain$cli
  version <- config$dependencies$tauri$version %||% pin
  latest <- identical(version, "latest")
  if (latest) {
    version <- tryCatch(tauri_latest_version(), error = function(e) {
      if (inherits(e, "shinytauri_crates_io_failed")) stop(e)
      cli::cli_abort(c(
        "Failed to look up the newest Tauri on crates.io",
        "i" = "Check your internet connection or set {.field dependencies.tauri.version} to a specific version"
      ), parent = e, class = "shinytauri_crates_io_failed")
    })
  }
  # Each header names where the version came from.
  origin <- if (latest) "the newest Tauri on crates.io" else "{.field dependencies.tauri.version}"
  set_version <- "Set {.field dependencies.tauri.version} to {.val {TAURI_MIN_VERSION}} or a later {TAURI_MAJOR}.x version, or remove it to use Tauri {pin}"

  if (is_nonempty_string(version) && grepl("^[0-9]+(\\.|$)", version) &&
      as.numeric(sub("^([0-9]+).*$", "\\1", version)) != TAURI_MAJOR) {
    cli::cli_abort(c(
      paste0("shinytauri builds Tauri {TAURI_MAJOR} apps, but ", origin, " is {.val {version}}"),
      "i" = "The shinytauri wrapper and project template are Tauri {TAURI_MAJOR} code.",
      "i" = set_version
    ), class = "shinytauri_tauri_major_unsupported")
  }
  if (!is_nonempty_string(version) || !grepl("^[0-9]+\\.[0-9]+\\.[0-9]+$", version)) {
    cli::cli_abort(c(
      paste0("A Tauri version has three parts, such as {.val {pin}}, but ", origin, " is {.val {version}}"),
      "i" = "Write the full version, or {.val latest} for the newest Tauri."
    ), class = "shinytauri_invalid_tauri_version")
  }
  if (numeric_version(version) < TAURI_MIN_VERSION) {
    cli::cli_abort(c(
      paste0("shinytauri builds Tauri {TAURI_MIN_VERSION} or later, but ", origin, " is {.val {version}}"),
      "i" = "The shinytauri wrapper is written and tested for Tauri {TAURI_MIN_VERSION}, so an earlier release cannot build it.",
      "i" = set_version
    ), class = "shinytauri_tauri_too_old")
  }
  if (numeric_version(version)[[1, 2]] > numeric_version(cli_version)[[1, 2]]) {
    cli::cli_warn(c(
      "Tauri {version} is a newer minor version than Tauri CLI {cli_version}, which shinytauri builds with",
      "i" = "The CLI may not know settings the newer Tauri added. If the build fails, set {.field dependencies.tauri.version} to {.val {pin}}, or update shinytauri."
    ), class = "shinytauri_tauri_cli_older")
  }
  version
}

#' Describe how far an export's Tauri is behind the newest Tauri
#'
#' Tauri has released fixes only for its newest minor version, so a version
#' `TAURI_SUPPORTED_MINORS` or more minor versions behind the newest Tauri on
#' crates.io is a problem. The newest is looked up with
#' [tauri_latest_version()] under a five-second timeout, which is restored on
#' exit. The check is advisory, so it finds no problem when the version is
#' `"latest"`, cannot be read as `major.minor`, or is not a Tauri
#' `TAURI_MAJOR` version; when the lookup fails; or when the newest Tauri has
#' another major version.
#'
#' @param config Full app configuration list.
#' @return A single sentence, or `NULL` when there is no problem to report.
#' @keywords internal
tauri_support_problem <- function(config) {
  if (identical(config$dependencies$tauri$version, "latest")) {
    return(NULL)
  }
  # The major and minor version numbers at the start of `x`, or NULL.
  major_minor <- function(x) {
    if (!is.character(x) || length(x) != 1L) return(NULL)
    parts <- regmatches(x, regexec("^([0-9]+)\\.([0-9]+)", x))[[1]]
    if (length(parts) == 0L) NULL else as.numeric(parts[2:3])
  }

  version <- resolve_runtime_version("tauri", config)
  in_use <- major_minor(version)
  if (is.null(in_use) || in_use[[1]] != TAURI_MAJOR) {
    return(NULL)
  }

  old <- options(timeout = 5)
  on.exit(options(old), add = TRUE)
  newest <- major_minor(tryCatch(
    suppressWarnings(tauri_latest_version()),
    error = function(e) NULL
  ))
  if (is.null(newest) || newest[[1]] != TAURI_MAJOR) {
    return(NULL)
  }

  behind <- newest[[2]] - in_use[[2]]
  if (behind < TAURI_SUPPORTED_MINORS) {
    return(NULL)
  }
  paste0("Tauri ", version, " is ", behind, " minor versions behind the newest Tauri, ",
         newest[[1]], ".", newest[[2]], ". Tauri has released fixes, security fixes included, ",
         "only for its newest minor version.")
}

#' Warn when an export uses a Tauri that is out of date
#'
#' Warns, with the sentence from [tauri_support_problem()], when the Tauri
#' version an export uses is `TAURI_SUPPORTED_MINORS` or more minor versions
#' behind the newest Tauri. Stays silent otherwise, including when the lookup
#' fails.
#'
#' @param config Full app configuration list.
#' @return `NULL`, invisibly.
#' @keywords internal
warn_if_tauri_unsupported <- function(config) {
  problem <- tauri_support_problem(config)
  if (!is.null(problem)) {
    cli::cli_warn(
      c(
        "{problem}",
        "i" = "Set {.field dependencies.tauri.version} to a newer version, or remove it to use the version shinytauri pins.",
        "i" = "Or update shinytauri, which moves its pinned version forward."
      ),
      class = "shinytauri_tauri_unsupported"
    )
  }
  invisible(NULL)
}
