# --- The app id rule ---
#
# An app id names a folder (`resources/apps/<id>`), a web address (`/<id>/`)
# and a file (`ui/assets/apps/<id>.<ext>`). The wrapper checks the same rule
# when it reads apps-manifest.json, so R and Rust accept the same ids.

# ASCII letters and digits, then the same with `_` and `-`. The letters are
# listed one by one because ranges such as `A-Z` depend on the locale in R
# (`?regex`).
SUITE_APP_ID_PATTERN <- "^[ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789][ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-]*$"

# Names Windows refuses for a file or folder, in any case.
WINDOWS_DEVICE_NAMES <- c("CON", "PRN", "AUX", "NUL",
                          paste0("COM", 1:9), paste0("LPT", 1:9))

#' Check the ids, names and descriptions of a suite's apps
#'
#' An app id must be 1 to 64 ASCII letters, digits, `_` or `-`, starting with
#' a letter or digit. It must not be `shinylive` in any case, the folder every
#' shinylive app shares, nor a name Windows keeps for a device (`CON`, `PRN`,
#' `AUX`, `NUL`, `COM1` to `COM9`, `LPT1` to `LPT9`) in any case. No two ids of
#' the suite may differ only in case, since macOS and Windows would give both
#' apps one folder.
#'
#' A missing or empty id, and two ids that are exactly equal, are left to
#' [validate_multi_app_config()], which has its own messages for them. Call
#' this function first: that one stops with an error of no class on an id or
#' name that is not text, as YAML reads `id: 2048`.
#'
#' An app's `name`, when given, must be one piece of text that is not `NA`,
#' as in [validate_suite_entries()]: YAML reads `name: 2048` as a number and
#' `name: NO` as a logical, so the error asks for quotes. An app's
#' `description`, when given, must be one value that is not `NA`. A number or
#' a logical is allowed there; the manifest holds it as text.
#'
#' @param apps List. The suite's `apps` entries.
#' @param call The environment the error names as its call.
#' @return `TRUE`, invisibly, when every app passes. Otherwise an error of
#'   class `shinytauri_invalid_app_id` or `shinytauri_invalid_app_field`.
#' @keywords internal
check_suite_app_ids <- function(apps, call = rlang::caller_env()) {
  abort_id <- function(message) {
    cli::cli_abort(message, class = "shinytauri_invalid_app_id", call = call,
                   .envir = parent.frame())
  }

  ids <- lapply(apps, function(app) app$id)
  given <- !vapply(ids, function(id) is.null(id) || identical(id, ""),
                   logical(1))
  apps <- apps[given]
  ids <- ids[given]

  for (id in ids) {
    # Before grepl(), which gives one result per value.
    if (!is.character(id) || length(id) != 1L || is.na(id)) {
      abort_id(c(
        "App id {.val {id}} is not text.",
        "i" = "Put it in quotes in {.file _shinytauri.yml}."
      ))
    }
    switch(app_id_break(id) %||% "",
      pattern = abort_id(c(
        "App id {.val {id}} cannot name a folder and a web address.",
        "i" = "Use 1 to 64 letters, digits, {.code _} or {.code -}, starting with a letter or digit."
      )),
      shinylive = abort_id("App id {.val {id}} is reserved for the files every shinylive app shares."),
      windows = abort_id("App id {.val {id}} is a reserved file name on Windows.")
    )
  }

  for (app in apps) {
    id <- app$id
    # YAML reads `name: 2048` as a number and `name: NO` as a logical.
    if (!is.null(app$name) && !rlang::is_string(app$name)) {
      cli::cli_abort(c(
        "App {.val {id}}'s {.field name} must be one piece of text.",
        "i" = "Put quotes around a number in the YAML, as in {.code name: '2024'}."
      ), class = "shinytauri_invalid_app_field", call = call)
    }
    if (!is.null(app$description) && !is_one_value(app$description)) {
      cli::cli_abort(
        "App {.val {id}}'s {.field description} must be one piece of text.",
        class = "shinytauri_invalid_app_field", call = call
      )
    }
  }

  # Every id is now ASCII text, so tolower() folds case as the file systems do.
  ids <- unlist(ids)
  folded <- tolower(ids)
  for (i in seq_along(ids)) {
    j <- match(TRUE, folded == folded[[i]] & ids != ids[[i]])
    if (!is.na(j)) {
      a <- ids[[i]]
      b <- ids[[j]]
      abort_id(c(
        "App ids {.val {a}} and {.val {b}} differ only in case.",
        "i" = "macOS and Windows would put both apps in one folder."
      ))
    }
  }

  invisible(TRUE)
}

# One text, number or logical value that is not NA.
is_one_value <- function(value) {
  (is.character(value) || is.numeric(value) || is.logical(value)) &&
    length(value) == 1L && !is.na(value)
}

# The part of the id rule that `id`, one string, breaks: "pattern",
# "shinylive" or "windows", or NULL when it fits. The pattern is checked
# first, so the other two compare ASCII text only.
app_id_break <- function(id) {
  if (!grepl(SUITE_APP_ID_PATTERN, id) || nchar(id, type = "chars") > 64L) {
    return("pattern")
  }
  if (identical(tolower(id), "shinylive")) {
    return("shinylive")
  }
  if (toupper(id) %in% WINDOWS_DEVICE_NAMES) {
    return("windows")
  }
  NULL
}

# --- The rules R shares with the wrapper ---
#
# The wrapper reads apps-manifest.json with the same rules
# (`apps_manifest.rs`), and both sides test them against the files in
# inst/tauri/wrapper/tests/fixtures: serve-paths.tsv and
# apps-manifest-suite.json.

# How a manifest names each part of the id rule, after `id` or
# `serve.subdir "<s>"`.
APP_ID_REASONS <- c(
  pattern = "cannot name a folder and a web address",
  shinylive = "is reserved for the files every shinylive app shares",
  windows = "is a reserved file name on Windows"
)

#' The folder a manifest value names under the resources folder
#'
#' The rule that turns a `serve.path`, `serve.site` or legacy `path` of
#' `apps-manifest.json` into a folder, the same in R and in the wrapper.
#' The value is split on `/`. It is refused when it is empty, starts with
#' `/`, or has a segment that is empty, `.` or `..`, or that holds `\`, `:`
#' or NUL. A first segment that is exactly `src` is dropped, since
#' shinyelectron's values keep its `src/` folder, and a value with no segment
#' left is refused: it would name the resources folder itself.
#'
#' @param value Character. The manifest's value.
#' @return The folder relative to `resources/`, its segments joined by `/`,
#'   such as `"apps/dash"` for `"src/apps/dash"`; `NULL` when the rule
#'   refuses the value.
#' @keywords internal
suite_resource_path <- function(value) {
  if (!rlang::is_string(value) || !nzchar(value)) {
    return(NULL)
  }
  segments <- strsplit(value, "/", fixed = TRUE)[[1]]
  # strsplit() leaves out the empty segment after a last `/`.
  if (endsWith(value, "/")) {
    segments <- c(segments, "")
  }
  # An R string cannot hold NUL (jsonlite ends a string at `\u0000`), so only
  # `\` and `:` are looked for.
  refused <- !nzchar(segments) | segments %in% c(".", "..") |
    grepl("\\", segments, fixed = TRUE) | grepl(":", segments, fixed = TRUE)
  if (any(refused)) {
    return(NULL)
  }
  if (identical(segments[[1]], "src")) {
    segments <- segments[-1]
  }
  if (length(segments) == 0L) {
    return(NULL)
  }
  paste(segments, collapse = "/")
}

#' Read a suite's apps manifest as the wrapper reads it
#'
#' Applies the wrapper's rules to `apps-manifest.json`, with the reasons it
#' gives. A JSON `null` counts as a missing member. An app's kind is
#' `serve.kind`, else `shinylive` or `container` when its own
#' `runtime_strategy` is one of those, else `native`; its strategy is
#' `serve.runtime_strategy`, else its own, else the manifest's; its type is
#' `type`, else `default_type`, else `r-shiny`. A native or container app's
#' folder is `serve.path`, else `serve.site`, else `path`, and a shinylive
#' app's site is `serve.site`, else `src/shinylive-site`, each through
#' [suite_resource_path()].
#'
#' The file must be strict JSON, as the wrapper's reader requires:
#' `jsonlite::read_json()` reads `//` and `/* */` comments and skips a
#' leading byte-order mark, so the file's text also goes through
#' `jsonlite::validate()`, which refuses both.
#'
#' Problems at the top of the file end the reading. Each app then gives at
#' most its first problem, in the order the rules are listed, and the ids and
#' sites are compared across the apps that pass.
#'
#' @param path Character. The path of `apps-manifest.json`.
#' @return `list(apps, site, problems)`. `problems` holds the reasons, and
#'   is empty when the file passes. Then `apps` holds one
#'   `list(id, kind, folder, subdir, strategy, type, icon)` per app, `folder`
#'   relative to `resources/` (`NULL` for a shinylive app) and `icon` `NULL`
#'   when there is none, and `site` is the shinylive site relative to
#'   `resources/`, or `NULL` when no app is a shinylive app. When the file is
#'   refused, `apps` is empty and `site` is `NULL`.
#' @keywords internal
read_suite_manifest <- function(path) {
  refused <- function(problem) list(apps = list(), site = NULL, problems = problem)
  # The parser's first line; the rest points at the place.
  first_line <- function(message) {
    c(strsplit(message, "\n", fixed = TRUE)[[1]], "")[[1]]
  }

  # A file that cannot be opened warns with the reason before the error.
  seen <- new.env()
  content <- tryCatch(
    withCallingHandlers(
      jsonlite::read_json(path, simplifyVector = FALSE),
      warning = function(w) {
        seen$warning <- conditionMessage(w)
        invokeRestart("muffleWarning")
      }
    ),
    error = function(e) e
  )
  if (inherits(content, "error")) {
    problem <- if (!is.null(seen$warning)) {
      paste("cannot be read:", seen$warning)
    } else {
      paste("not valid JSON:", first_line(conditionMessage(content)))
    }
    return(refused(problem))
  }

  # read_json() reads comments and skips a byte-order mark, which the
  # wrapper's serde_json refuses; validate() refuses both. This runs after
  # read_json() so that its reasons come first: a file that has parsed holds
  # UTF-8 and no NUL, which readChar() would cut with a warning.
  strict <- jsonlite::validate(readChar(path, file.size(path), useBytes = TRUE))
  if (!isTRUE(strict)) {
    return(refused(paste("not valid JSON:", first_line(attr(strict, "err")))))
  }
  resolve_suite_manifest(content)
}

#' The reasons a parsed apps manifest is refused
#'
#' R's copy of the rules the wrapper applies to `apps-manifest.json`: the
#' problems [resolve_suite_manifest()] finds, without the apps it resolves.
#' [read_suite_manifest()] also gives the reasons for a file that cannot be
#' read or is not strict JSON.
#'
#' @inheritParams resolve_suite_manifest
#' @return Character. The reasons, empty when the manifest passes.
#' @keywords internal
suite_manifest_problems <- function(manifest) {
  resolve_suite_manifest(manifest)$problems
}

#' Apply the manifest rules to a parsed apps manifest
#'
#' @param manifest The manifest as `jsonlite::read_json(simplifyVector =
#'   FALSE)` reads it.
#' @return As [read_suite_manifest()].
#' @keywords internal
resolve_suite_manifest <- function(manifest) {
  refused <- function(problems) list(apps = list(), site = NULL, problems = problems)
  top <- if (is_json_object(manifest)) manifest else list()

  apps <- top[["apps"]]
  problems <- c(
    if (!is.list(apps) || !is.null(names(apps)) || length(apps) == 0L) {
      "apps must be a list of one or more apps"
    },
    not_text_problems(top, c("default_type", "runtime_strategy"), prefix = "")
  )
  if (length(problems) > 0L) {
    return(refused(problems))
  }

  resolved <- list()
  for (n in seq_along(apps)) {
    app <- resolve_suite_app(apps[[n]], n, top)
    if (is.null(app[["problem"]])) {
      resolved <- c(resolved, list(app))
    } else {
      problems <- c(problems, app[["problem"]])
    }
  }

  # Ids are ASCII text once they pass, so folding A-Z is enough.
  ids <- vapply(resolved, function(app) app[["id"]], character(1))
  folded <- chartr("ABCDEFGHIJKLMNOPQRSTUVWXYZ", "abcdefghijklmnopqrstuvwxyz", ids)
  for (i in which(duplicated(folded))) {
    first <- ids[[match(folded[[i]], folded)]]
    problems <- c(problems, sprintf('apps "%s" and "%s" have ids equal ignoring case',
                                    first, ids[[i]]))
  }

  live <- Filter(function(app) !is.null(app[["site"]]), resolved)
  for (app in live[-1]) {
    if (!identical(app[["site"]], live[[1]][["site"]])) {
      problems <- c(problems, sprintf('apps "%s" and "%s" name different shinylive sites',
                                      live[[1]][["id"]], app[["id"]]))
    }
  }

  if (length(problems) > 0L) {
    return(refused(problems))
  }
  list(
    apps = lapply(resolved, function(app) app[setdiff(names(app), "site")]),
    site = if (length(live) > 0L) live[[1]][["site"]],
    problems = character(0)
  )
}

#' Apply the manifest rules to one app of a parsed apps manifest
#'
#' @param entry The app's entry.
#' @param n Integer. The app's position, from 1.
#' @param top The manifest's top level, as a named list.
#' @return `list(problem)` with the app's first problem, or the app as
#'   [read_suite_manifest()] gives it, with its shinylive `site` added.
#' @keywords internal
resolve_suite_app <- function(entry, n, top) {
  fail <- function(...) list(problem = paste0(...))

  entry <- if (is_json_object(entry)) entry else list()
  id <- entry[["id"]]
  if (!rlang::is_string(id)) {
    return(fail("app ", n, " has no text id"))
  }
  who <- paste0('app "', id, '"')
  if (!rlang::is_string(entry[["name"]])) {
    return(fail(who, " has no text name"))
  }
  members <- c("description", "type", "runtime_strategy", "icon", "path")
  problem <- not_text_problems(entry, members, prefix = paste0(who, ": "))
  if (length(problem) > 0L) {
    return(fail(problem[[1]]))
  }
  serve <- entry[["serve"]]
  if (!is.null(serve) && !is_json_object(serve)) {
    return(fail(who, ": serve is not an object"))
  }
  members <- c("kind", "path", "site", "subdir", "runtime_strategy")
  problem <- not_text_problems(serve, members, prefix = paste0(who, ": serve."))
  if (length(problem) > 0L) {
    return(fail(problem[[1]]))
  }

  broken <- app_id_break(id)
  if (!is.null(broken)) {
    return(fail(who, ": id ", APP_ID_REASONS[[broken]]))
  }
  subdir <- serve[["subdir"]]
  broken <- if (!is.null(subdir)) app_id_break(subdir)
  if (!is.null(broken)) {
    return(fail(who, ': serve.subdir "', subdir, '" ', APP_ID_REASONS[[broken]]))
  }

  kinds <- c("shinylive", "container", "native")
  own_strategy <- entry[["runtime_strategy"]]
  kind <- serve[["kind"]] %||%
    (if (isTRUE(own_strategy %in% kinds[1:2])) own_strategy else "native")
  if (!kind %in% kinds) {
    return(fail(who, ': serve.kind "', kind, '" is not shinylive, container or native'))
  }
  strategy <- serve[["runtime_strategy"]] %||% own_strategy %||% top[["runtime_strategy"]]
  fits <- switch(kind, shinylive = "shinylive", container = "container",
                 native = c("system", "bundled", "auto-download"))
  if (is.null(strategy) || !strategy %in% fits) {
    shown <- if (is.null(strategy)) "none" else paste0('"', strategy, '"')
    return(fail(who, ': kind "', kind, '" does not fit runtime_strategy ', shown))
  }

  # A shinylive app runs from the shared site; the others from a folder.
  places <- if (kind == "shinylive") {
    list("serve.site" = serve[["site"]] %||% "src/shinylive-site")
  } else {
    list("serve.path" = serve[["path"]], "serve.site" = serve[["site"]],
         "path" = entry[["path"]])
  }
  places <- Filter(Negate(is.null), places)
  if (length(places) == 0L) {
    return(fail(who, ": no serve.path, serve.site or path"))
  }
  value <- places[[1]]
  place <- suite_resource_path(value)
  if (is.null(place)) {
    return(fail(who, ": ", names(places)[[1]], ' "', value,
                '" does not name a folder under resources'))
  }

  list(
    id = id,
    kind = kind,
    folder = if (kind != "shinylive") place,
    subdir = subdir %||% id,
    strategy = strategy,
    type = entry[["type"]] %||% top[["default_type"]] %||% "r-shiny",
    icon = entry[["icon"]],
    site = if (kind == "shinylive") place
  )
}

# A JSON object as jsonlite reads it with simplifyVector = FALSE: a list with
# names, which an array lacks.
is_json_object <- function(x) {
  is.list(x) && !is.null(names(x))
}

# "<prefix><member> is not text" for each of `members` of the object `x`
# that is present and not text. A JSON null reads as missing.
not_text_problems <- function(x, members, prefix) {
  bad <- vapply(members, function(member) {
    value <- x[[member]]
    !is.null(value) && !rlang::is_string(value)
  }, logical(1))
  if (!any(bad)) {
    return(character(0))
  }
  paste0(prefix, members[bad], " is not text")
}

# --- The shinylive assets of R and Python apps ---

#' Check that a suite's R and Python shinylive apps use the same assets
#'
#' R's and Python's shinylive exporters write one `shinylive/` folder for the
#' whole suite and skip a file that is already there, so the apps of the
#' language exported second would run on the first one's assets. When a suite
#' has shinylive apps in both languages, the assets version each exporter
#' uses is read, and the export stops if they differ.
#'
#' A version that cannot be read gives a warning, and the export goes on.
#'
#' @param types Character. Each app's resolved type, such as `"r-shiny"`.
#' @param strategies Character. Each app's resolved runtime strategy, in the
#'   order of `types`.
#' @return `TRUE`, invisibly. Otherwise an error of class
#'   `shinytauri_shinylive_assets_differ`.
#' @keywords internal
check_shinylive_assets <- function(types, strategies) {
  live <- strategies == "shinylive"
  if (!any(live & startsWith(types, "r-")) ||
      !any(live & startsWith(types, "py-"))) {
    return(invisible(TRUE))
  }

  warn_unknown <- function(who) {
    cli::cli_warn(c(
      "Could not read the shinylive assets version that {who} uses.",
      "i" = "R and Python shinylive apps share one {.file shinylive} folder, so check that both use the same assets version."
    ), class = "shinytauri_shinylive_assets_unknown")
  }

  v_r <- r_shinylive_assets_version()
  if (is.null(v_r)) {
    warn_unknown("R's shinylive package")
    return(invisible(TRUE))
  }
  v_py <- py_shinylive_assets_version()
  if (is.null(v_py)) {
    warn_unknown("Python's shinylive")
    return(invisible(TRUE))
  }

  if (!identical(v_r, v_py)) {
    cli::cli_abort(c(
      "R and Python shinylive apps in one suite need the same shinylive assets.",
      "x" = "R's shinylive package uses assets {v_r}; Python's uses {v_py}.",
      "i" = "Update the older package so both use one version, or set SHINYLIVE_ASSETS_VERSION={v_py} for R."
    ), class = "shinytauri_shinylive_assets_differ")
  }

  invisible(TRUE)
}

#' Read the shinylive assets version R's exporter uses
#'
#' The R shinylive package reads the `SHINYLIVE_ASSETS_VERSION` environment
#' variable first, so setting it changes the version read here.
#'
#' @return The version as text, such as `"0.10.12"`, or `NULL` when it cannot
#'   be read, as when the shinylive package is not installed.
#' @keywords internal
r_shinylive_assets_version <- function() {
  tryCatch(shinylive::assets_version(), error = function(e) NULL)
}

#' Read the shinylive assets version Python's exporter uses
#'
#' Runs the program [convert_py_to_shinylive()] exports with: the `shinylive`
#' command when it is on the `PATH`, and otherwise `python -m shinylive`.
#'
#' @return The last line the program prints that is not empty, trimmed, such
#'   as `"0.10.8"`. `NULL` when there is no Python, or the program cannot
#'   start, fails or runs longer than 60 seconds.
#' @keywords internal
py_shinylive_assets_version <- function() {
  if (nzchar(Sys.which("shinylive"))) {
    command <- "shinylive"
    args <- c("assets", "version")
  } else {
    command <- find_python_command()
    if (is.null(command)) {
      return(NULL)
    }
    args <- c("-m", "shinylive", "assets", "version")
  }

  # A program that cannot start throws even with error_on_status = FALSE. A
  # timeout gives a status that is not 0 and does not throw.
  result <- tryCatch(
    processx::run(command, args, env = python_subprocess_env(),
                  error_on_status = FALSE, timeout = 60),
    error = function(e) NULL
  )
  if (is.null(result) || !isTRUE(result$status == 0L)) {
    return(NULL)
  }

  lines <- trimws(strsplit(result$stdout, "\n", fixed = TRUE)[[1]])
  lines <- lines[nzchar(lines)]
  if (length(lines) == 0L) {
    return(NULL)
  }
  lines[[length(lines)]]
}
