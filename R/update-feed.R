# The local feed of run_tauri_app(update_version = ), which offers a newer
# version so that the update check can be tried without a release.

#' Check that a project can try an update
#'
#' Called before the app is built, which takes a while.
#'
#' @param app_dir Character. The Tauri project directory.
#' @param version The `update_version` argument of [run_tauri_app()].
#' @param call Environment. The call to name in the errors.
#' @return `NULL`, invisibly. Stops with class
#'   * `shinytauri_invalid_update_version` unless `version` is one text of
#'     three numbers, such as `"2.0.0"`, and newer than the app;
#'   * `shinytauri_updates_not_exported` when the project was built without
#'     updates, so that the app has no updater;
#'   * `shinytauri_httpuv_missing` when httpuv, which serves the feed, is not
#'     installed.
#' @keywords internal
check_update_rehearsal <- function(app_dir, version, call = rlang::caller_env()) {
  number <- "(0|[1-9][0-9]*)"
  pattern <- paste0("^", number, "\\.", number, "\\.", number, "\\z")
  if (!is_nonempty_string(version) || !grepl(pattern, version, perl = TRUE, useBytes = TRUE)) {
    cli::cli_abort(c(
      "{.arg update_version} must be one text of three numbers.",
      "i" = "Such as {.val 2.0.0}, with no {.val v} in front and no prerelease part."
    ), class = "shinytauri_invalid_update_version", call = call)
  }

  conf <- jsonlite::read_json(fs::path(app_dir, "src-tauri", "tauri.conf.json"))
  settings <- jsonlite::read_json(fs::path(app_dir, "resources", "shinytauri.json"))
  if (is.null(conf$plugins$updater) || is.null(settings$updates)) {
    cli::cli_abort(c(
      "{.path {app_dir}} was built without automatic updates, so it has no update to try.",
      "i" = "Turn them on with {.fn enable_auto_updates}, then run {.fn export} again."
    ), class = "shinytauri_updates_not_exported", call = call)
  }

  if (!is_newer_version(version, conf$version)) {
    cli::cli_abort(c(
      "{.arg update_version} must be newer than the app, which has version {.val {conf$version}}.",
      "i" = "The app would say that it is up to date."
    ), class = "shinytauri_invalid_update_version", call = call)
  }

  if (!requireNamespace("httpuv", quietly = TRUE)) {
    cli::cli_abort(c(
      "{.arg update_version} needs the {.pkg httpuv} package, which serves the update feed.",
      "i" = "Install it with {.code install.packages(\"httpuv\")}."
    ), class = "shinytauri_httpuv_missing", call = call)
  }
  invisible(NULL)
}

# Whether `version`, three numbers, is newer than the app's own version, which
# can have a prerelease or build part. The order is the updater's.
is_newer_version <- function(version, own) {
  numbers <- function(x) as.numeric(strsplit(sub("[-+].*", "", x), ".", fixed = TRUE)[[1]])
  steps <- numbers(version) - numbers(own)
  steps <- steps[steps != 0]
  # A release is newer than its own prereleases.
  if (length(steps) == 0) grepl("^[0-9.]+-", own) else steps[[1]] > 0
}

#' Start a local update feed
#'
#' Serves a folder that holds only `latest.json`, which offers `version` for
#' every system, on a free port of `127.0.0.1`. The update files it names do not
#' exist, so a download fails. httpuv answers from a thread of its own, also
#' while R waits for the app. Only a request to that address gets an answer, so
#' that no website the user has open can read the feed.
#'
#' Stop it with [stop_update_feed()], whatever happens. Register that first:
#'
#' ```r
#' feed <- NULL
#' on.exit(stop_update_feed(feed), add = TRUE)
#' feed <- start_update_feed(version)
#' ```
#'
#' @param version Character. The version to offer.
#' @param call Environment. The call to name in the error.
#' @return A list: `url`, the address of `latest.json`; `dir`, the folder; and
#'   `server`, from [httpuv::startServer()]. Stops with class
#'   `shinytauri_update_feed_failed` when the server does not start.
#' @keywords internal
start_update_feed <- function(version, call = rlang::caller_env()) {
  feed <- list(dir = tempfile("shinytauri-update-feed-"))
  ready <- FALSE
  on.exit(if (!ready) stop_update_feed(feed), add = TRUE)
  dir.create(feed$dir)
  tryCatch({
    port <- httpuv::randomPort(host = "127.0.0.1")
    address <- paste0("127.0.0.1:", port)
    feed$url <- paste0("http://", address, "/latest.json")

    targets <- paste(rep(c("darwin", "windows", "linux"), each = 2),
                     c("aarch64", "x86_64"), sep = "-")
    entry <- list(signature = "none", url = paste0("http://", address, "/no-such-file"))
    write_latest_json(file.path(feed$dir, "latest.json"), version,
                      stats::setNames(rep(list(entry), length(targets)), targets))

    files <- httpuv::staticPath(
      feed$dir, indexhtml = FALSE, fallthrough = FALSE,
      headers = list("Cache-Control" = "no-store"),
      validation = sprintf('"Host" == "%s"', address)
    )
    suspendInterrupts(
      feed$server <- httpuv::startServer("127.0.0.1", port,
                                         list(staticPaths = list("/" = files)))
    )
  }, error = function(e) {
    cli::cli_abort("The local update feed did not start.", parent = e,
                   class = "shinytauri_update_feed_failed", call = call)
  })
  ready <- TRUE
  feed
}

#' Stop a local update feed
#'
#' Runs when a run ends, however it ends, so a step that fails only says so and
#' the next one still runs. Ctrl+C waits until both are done.
#'
#' @param feed List from [start_update_feed()], or `NULL`.
#' @return `NULL`, invisibly.
#' @keywords internal
stop_update_feed <- function(feed) {
  attempt <- function(step, what) {
    tryCatch(step, error = function(e) {
      cli::cli_alert_warning("Could not {what}: {conditionMessage(e)}")
    })
  }
  if (!is.null(feed)) {
    suspendInterrupts({
      if (!is.null(feed$server)) {
        attempt(httpuv::stopServer(feed$server), "stop the local update feed")
      }
      attempt(unlink(feed$dir, recursive = TRUE), "delete the folder of the local update feed")
    })
  }
  invisible(NULL)
}
