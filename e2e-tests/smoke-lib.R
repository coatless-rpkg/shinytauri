# Helpers for the smoke scripts in e2e-tests/: reading their options, the
# wrapper's `[shinytauri]` debug lines (SHINYTAURI_DEBUG=1), and the
# processes to start, stop and look for. Base R, with jsonlite and yaml to
# read settings, and fs and processx for files and processes.
#
# smoke.R and check-page-script.R source this file from the package root,
# and e2e-tests/tests/test-smoke.R from e2e-tests/tests.

SMOKE_USAGE <- paste(
  "Usage: Rscript e2e-tests/smoke.R",
  "--strategy shinylive|system|bundled|auto-download|container [options],",
  "or --project <dir> [options]"
)

# The strategies smoke.R can export with.
SMOKE_STRATEGIES <- c("shinylive", "system", "bundled", "auto-download",
                      "container")

# The statuses that end a start with an error.
SMOKE_ERROR_PHASES <- c("error", "install_error", "server_crashed")

# The app page: the loopback root the wrapper loads once the backend is
# ready, or a suite's shinylive app's folder on the shared server.
APP_PAGE_PATTERN <- "^http://127\\.0\\.0\\.1:[0-9]+/([A-Za-z0-9][A-Za-z0-9_-]*/)?$"

# A suite's launcher: its shell URL, `http://tauri.localhost/` on Windows.
LAUNCHER_PAGE_PATTERN <- "^(tauri://localhost|http://tauri\\.localhost)/launcher\\.html$"

# Whether each URL is the startup page, `lifecycle.html`, once any query and
# fragment are dropped: a suite opens it as `lifecycle.html?app=<id>`.
smoke_is_lifecycle_url <- function(url) {
  grepl("lifecycle\\.html$", sub("[?#].*$", "", url))
}

# `[shinytauri] mark <name> <ms>ms`, then ` <detail>` for some marks.
MARK_PATTERN <- "^\\[shinytauri\\] mark ([A-Za-z0-9_]+) ([0-9]+)ms(?: (.*))?$"

# The line commands.rs's ipc_line() prints for each lifecycle_next reply.
IPC_PATTERN <- paste0(
  "^\\[shinytauri\\] ipc lifecycle_next after=(null|[0-9]+) seq=([0-9]+) ",
  "items=([0-9]+) waited=([0-9]+)ms phases=([^ ]*) from (.+)$"
)

# The options that may repeat; each keeps every value, in order.
SMOKE_REPEATED <- c("expect_line", "expect_no_line", "expect_opened",
                    "expect_log")

# The repeated options whose values are `<n>:<regex>`, naming a launch.
SMOKE_LAUNCH_SPECS <- c("expect_line", "expect_no_line")

# The options that take no value; each is TRUE when given.
SMOKE_SWITCHES <- c("kill_container", "probe_download", "second_launch",
                    "same_window_size", "wayland")

# The files the IPC probe downloads under --probe-download: its
# downloadButton's and its downloadLink's.
SMOKE_DOWNLOADS <- c("report.csv", "link.csv")

# The seconds a --second-launch copy has to exit in.
SECOND_LAUNCH_WAIT <- 10

# The options, with the defaults filled in. Stops on an unknown option, a
# missing value, or a run with neither --strategy nor --project. `os` is
# the system the run is on, as detect_current_platform() names it.
smoke_args <- function(args, os = NULL) {
  opts <- list(
    app = "inst/demos/demo-single", strategy = NULL, project = NULL,
    launch = "bundle", launches = 1, stop = "close",
    expect_title = NULL, expect_error = NULL, expect_blocked = NULL,
    expect_opened = NULL, expect_frame = NULL, click_at = NULL, key = NULL,
    home = NULL, answers = NULL, prefs = NULL,
    wait_line = NULL, page_env = NULL,
    expect_line = NULL, expect_no_line = NULL,
    expect_log = NULL,
    engine = "docker", kill_container = FALSE, probe_download = FALSE,
    second_launch = FALSE, same_window_size = FALSE, wayland = FALSE,
    out = "smoke-out", timeout = 120
  )
  i <- 1L
  while (i <= length(args)) {
    flag <- args[[i]]
    name <- gsub("-", "_", sub("^--", "", flag), fixed = TRUE)
    if (!startsWith(flag, "--") || !name %in% names(opts)) {
      stop("Unknown option: ", flag, "\n", SMOKE_USAGE, call. = FALSE)
    }
    if (name %in% SMOKE_SWITCHES) {
      opts[[name]] <- TRUE
      i <- i + 1L
      next
    }
    if (i == length(args)) {
      stop(flag, " needs a value", call. = FALSE)
    }
    value <- args[[i + 1L]]
    if (name %in% SMOKE_REPEATED) value <- c(opts[[name]], value)
    opts[[name]] <- value
    i <- i + 2L
  }

  if (is.null(opts$strategy) && is.null(opts$project)) {
    stop("Give --strategy ", paste(SMOKE_STRATEGIES, collapse = "|"),
         ", or --project <dir>.\n", SMOKE_USAGE, call. = FALSE)
  }
  one_of <- function(flag, value, choices) {
    if (!is.null(value) && !value %in% choices) {
      last <- length(choices)
      stop(flag, " must be ", paste(choices[-last], collapse = ", "), " or ",
           choices[[last]], ", not ", value, call. = FALSE)
    }
  }
  one_of("--strategy", opts$strategy, SMOKE_STRATEGIES)
  one_of("--launch", opts$launch, c("bundle", "run"))
  one_of("--stop", opts$stop, c("close", "kill", "early"))
  one_of("--engine", opts$engine, c("docker", "podman"))
  if (opts$kill_container && opts$stop != "close") {
    stop("--kill-container needs --stop close", call. = FALSE)
  }
  opts$launches <- whole_number("--launches", opts$launches)
  opts$timeout <- whole_number("--timeout", opts$timeout)
  for (name in SMOKE_LAUNCH_SPECS) {
    flag <- paste0("--", gsub("_", "-", name, fixed = TRUE))
    for (value in opts[[name]]) {
      if (!grepl("^[0-9]+:.+", value)) {
        stop(flag, " needs <n>:<regex>, not ", value, call. = FALSE)
      }
      n <- smoke_spec_launch(value)
      if (n < 1 || n > opts$launches) {
        # A launch that never runs would pass its expectations unchecked.
        stop(flag, " ", value, " names launch ", n, "; --launches is ",
             opts$launches, call. = FALSE)
      }
    }
  }
  if (!is.null(opts$click_at)) {
    opts$click_at <- smoke_click_point(opts$click_at)
    if (is.null(opts$expect_title)) {
      stop("--click-at needs --expect-title: the click waits for a title ",
           "that matches it", call. = FALSE)
    }
  }
  if ((opts$same_window_size || opts$wayland) && opts$launch != "run") {
    # A bundle saves the window's size in the real home.
    stop("--same-window-size and --wayland need --launch run", call. = FALSE)
  }
  if (opts$same_window_size && opts$launches < 2) {
    stop("--same-window-size needs --launches 2 or more", call. = FALSE)
  }
  if (!is.null(opts$page_env) && !identical(os, "linux")) {
    stop("--page-env works on Linux only", call. = FALSE)
  }
  if (opts$wayland && !identical(os, "linux")) {
    stop("--wayland works on Linux only", call. = FALSE)
  }
  if (opts$wayland && (!is.null(opts$click_at) || !is.null(opts$key))) {
    # xdotool reaches X windows only.
    stop("--wayland takes no --click-at or --key", call. = FALSE)
  }
  if (!is.null(opts$key)) {
    # xdotool sends the key, as it does the click.
    if (!identical(os, "linux")) {
      stop("--key works on Linux only", call. = FALSE)
    }
    suite <- if (is.null(opts$project)) {
      smoke_is_suite(opts$app)
    } else {
      smoke_suite_project(opts$project)
    }
    if (!suite) {
      stop("--key needs a suite: it goes back to the launcher", call. = FALSE)
    }
  }
  opts
}

# Whether `app` is a suite: its `_shinytauri.yml` lists two or more apps,
# as export() tells (is_multi_app()).
smoke_is_suite <- function(app) {
  yml <- file.path(app, "_shinytauri.yml")
  if (!file.exists(yml)) {
    return(FALSE)
  }
  apps <- yaml::read_yaml(yml)$apps
  is.list(apps) && length(apps) >= 2L
}

# Whether the generated project `project` is a suite's: it has an apps
# manifest, `resources/apps-manifest.json`, as sitrep_project() tells.
smoke_suite_project <- function(project) {
  file.exists(file.path(project, "resources", "apps-manifest.json"))
}

# The name `app` is exported with. A suite keeps its own, `app.name`, which
# titles its launcher, so a click can wait for it; a single app
# is renamed `Smoke <app> <strategy>`.
smoke_app_name <- function(app, strategy) {
  if (smoke_is_suite(app)) {
    return(yaml::read_yaml(file.path(app, "_shinytauri.yml"))$app$name)
  }
  paste("Smoke", basename(app), strategy)
}

# The point of a --click-at value, "<x>,<y>" in whole pixels from the
# window's top-left corner.
smoke_click_point <- function(value) {
  n <- suppressWarnings(as.numeric(strsplit(value, ",", fixed = TRUE)[[1]]))
  if (length(n) != 2L || anyNA(n) || any(n < 0) || any(n != round(n))) {
    stop("--click-at must be <x>,<y> in whole pixels, not ", value,
         call. = FALSE)
  }
  c(x = n[[1]], y = n[[2]])
}

# A bundle launch reads neither SHINYTAURI_HOME nor SHINYTAURI_ANSWERS,
# so it would wait at a prompt, and put its files in the real home.
smoke_launch_check <- function(opts) {
  given <- !vapply(opts[c("home", "answers", "prefs")], is.null, logical(1))
  if (opts$launch == "bundle" && any(given)) {
    stop("--home, --answers and --prefs need --launch run", call. = FALSE)
  }
}

# The launch an --expect-line or --expect-no-line value names, and its
# regular expression: the text before the first colon, and the rest.
smoke_spec_launch <- function(spec) {
  as.numeric(sub(":.*$", "", spec))
}
smoke_spec_regex <- function(spec) {
  sub("^[0-9]+:", "", spec)
}

# Why launch `launch` fails the `<n>:<regex>` specs that name it: a text for
# each regex no line matches, or, with `negate`, that some line matches.
smoke_expect_lines <- function(lines, launch, specs, negate = FALSE) {
  specs <- specs[smoke_spec_launch(specs) == launch]
  failures <- character(0)
  for (regex in smoke_spec_regex(specs)) {
    if (any(grepl(regex, lines, perl = TRUE)) == negate) {
      failures <- c(failures, sprintf(
        "launch %d has %s line matching %s", launch,
        if (negate) "a" else "no", regex
      ))
    }
  }
  failures
}

whole_number <- function(flag, value) {
  n <- suppressWarnings(as.numeric(value))
  if (length(n) != 1L || is.na(n) || n < 1 || n != round(n)) {
    stop(flag, " must be a whole number of 1 or more, not ", value,
         call. = FALSE)
  }
  n
}

# Which lines are the debug line `[shinytauri] <prefix>...`.
debug_hits <- function(lines, prefix) {
  startsWith(lines, paste0("[shinytauri] ", prefix))
}

# The text after `[shinytauri] <prefix>` on each such line, in order.
debug_values <- function(lines, prefix) {
  substring(lines[debug_hits(lines, prefix)],
            nchar(paste0("[shinytauri] ", prefix)) + 1L)
}

# The `page_started` or `page_finished` marks (`event`) of the main window,
# in order: `at`, the index of each in `lines`, and `url`, its page.
smoke_page_marks <- function(lines, event) {
  pattern <- sprintf("^\\[shinytauri\\] mark %s [0-9]+ms (.+)$", event)
  at <- grep(pattern, lines)
  list(at = at, url = sub(pattern, "\\1", lines[at]))
}

# The URL of every page the main window finished loading, in order.
smoke_page_urls <- function(lines) {
  smoke_page_marks(lines, "page_finished")$url
}

# The URL of the first app page that finished loading, or NULL.
smoke_app_page <- function(lines) {
  urls <- smoke_page_urls(lines)
  app <- urls[grepl(APP_PAGE_PATTERN, urls)]
  if (length(app) == 0L) NULL else app[[1]]
}

# The URLs that SHINYTAURI_NO_OPEN kept out of the browser.
smoke_opened <- function(lines) {
  debug_values(lines, "Would open in the browser: ")
}

# The probe's downloads that no `Download finished: <path>` line names yet:
# each of SMOKE_DOWNLOADS that no such line ends with as a file name, after
# a `/` or a `\`. A `Download failed: ` line counts for none.
smoke_downloads_missing <- function(lines) {
  finished <- grep("Download finished: ", lines, value = TRUE, fixed = TRUE)
  seen <- vapply(SMOKE_DOWNLOADS, function(name) {
    any(endsWith(finished, paste0("/", name)) |
          endsWith(finished, paste0("\\", name)))
  }, logical(1))
  unname(SMOKE_DOWNLOADS[!seen])
}

# Every log file the wrapper wrote in the home `home`: each
# `app-YYYY-MM-DD.log` in an app's `logs` folder,
# `<home>/.shinytauri/apps/<slug>/logs/`, in order.
smoke_log_files <- function(home) {
  apps <- list.dirs(file.path(home, ".shinytauri", "apps"),
                    recursive = FALSE)
  sort(list.files(file.path(apps, "logs"),
                  pattern = "^app-[0-9]{4}-[0-9]{2}-[0-9]{2}\\.log$",
                  full.names = TRUE))
}

# Why the log files `files` fail --expect-log: a text for each regex in
# `regexes` that no line of any of them matches.
smoke_log_failures <- function(files, regexes) {
  lines <- unlist(lapply(files, function(file) {
    sub("\r$", "", readLines(file, warn = FALSE, encoding = "UTF-8"))
  }))
  failures <- character(0)
  for (regex in regexes) {
    if (!any(grepl(regex, lines, perl = TRUE))) {
      failures <- c(failures,
                    paste("no line of the log file matches", regex))
    }
  }
  failures
}

# The main window's size that the app `slug` saved in its window-state.json
# in the home `home`, in logical pixels, or NULL without one.
smoke_window_size <- function(home, slug) {
  path <- file.path(home, ".shinytauri", "apps", slug, "window-state.json")
  if (!file.exists(path)) {
    return(NULL)
  }
  bounds <- jsonlite::read_json(path)$bounds
  c(width = bounds$width, height = bounds$height)
}

# Why a launch that saved the window size `size` fails, given `first`, the
# size launch 1 saved, or NULL to compare with none: nobody resizes the
# window, so every launch must save the same size.
smoke_window_size_failures <- function(size, first) {
  if (is.null(size)) {
    return("the app saved no window size")
  }
  if (is.null(first) || all(size == first)) {
    return(character(0))
  }
  sprintf("the window's saved size is %s, and launch 1's was %s",
          paste(size, collapse = "x"), paste(first, collapse = "x"))
}

# The pattern of the line that libwayland prints under WAYLAND_DEBUG when the
# window says which part of it is not shadow: x, y, width and height.
WAYLAND_GEOMETRY <- "set_window_geometry\\((-?[0-9]+), (-?[0-9]+), ([0-9]+), ([0-9]+)\\)"

# Whether each line is one of libwayland's under WAYLAND_DEBUG, such as
# `[1234567.890]  -> wl_surface@33.commit()`.
smoke_is_wayland_line <- function(lines) {
  grepl(paste0("^", WAYLAND_START), lines, perl = TRUE)
}
WAYLAND_START <- "\\[ *[0-9]+\\.[0-9]+\\] +(-> )?[a-z0-9_]+@[0-9]+\\."

# `lines` with the app's text and libwayland's on lines of their own.
# libwayland writes a line in several pieces, so the app's can land inside it,
# and would go with it when libwayland's lines are dropped.
smoke_split_wayland <- function(lines) {
  split_before <- function(lines, start) {
    parts <- strsplit(gsub(paste0("(?<!^)(?=", start, ")"), "\n", lines, perl = TRUE),
                      "\n", fixed = TRUE)
    parts[lengths(parts) == 0L] <- ""
    as.character(unlist(parts))
  }
  lines <- split_before(lines, WAYLAND_START)
  app <- "\\[shinytauri\\] |\\[[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:.]+Z\\] \\["
  mixed <- smoke_is_wayland_line(lines)
  as.character(unlist(Map(function(line, mixed) {
    if (mixed) split_before(line, app) else line
  }, lines, mixed), use.names = FALSE))
}

# The window's last size on a Wayland display, with the title bar that GTK
# draws and without its shadow, or NULL when no line gives one.
smoke_wayland_size <- function(lines) {
  hits <- regmatches(lines, regexec(WAYLAND_GEOMETRY, lines))
  hits <- hits[lengths(hits) > 0L]
  if (length(hits) == 0L) return(NULL)
  last <- as.numeric(hits[[length(hits)]][4:5])
  c(width = last[[1]], height = last[[2]])
}

# Why a --wayland launch fails: the window on the display, `shown`, must be
# taller than the size the app saved, `saved`, by GTK's title bar. `saved` is
# NULL when there is none, which fails the launch elsewhere.
smoke_wayland_failures <- function(shown, saved) {
  if (is.null(shown)) {
    return("the app's window said no size to the Wayland display")
  }
  if (is.null(saved) || shown[["height"]] > saved[["height"]]) {
    return(character(0))
  }
  sprintf(paste("the window is %s on the display and its saved size is %s:",
                "the saved size counts GTK's title bar, or GTK drew none"),
          paste(shown, collapse = "x"), paste(saved, collapse = "x"))
}

# Why a --second-launch copy fails: it must exit
# with status 0 (`status`, NULL when it did not exit within
# SECOND_LAUNCH_WAIT) and print a stdout line (`stdout_lines`) that says the
# app is already running, and the first copy's lines since it started
# (`first_lines`) must show the request. `label` names the copy, "early" or
# "late".
smoke_second_launch_failures <- function(status, stdout_lines, first_lines,
                                         label) {
  what <- paste("the", label, "second launch")
  failures <- character(0)
  if (is.null(status) || is.na(status)) {
    failures <- c(failures, sprintf("%s did not exit within %d s", what,
                                    SECOND_LAUNCH_WAIT))
  } else if (status != 0) {
    failures <- c(failures, sprintf("%s exited with status %s", what, status))
  }
  said <- "is already running\\.$"
  if (!any(grepl(said, stdout_lines, perl = TRUE))) {
    failures <- c(failures, sprintf("%s printed no stdout line matching %s",
                                    what, said))
  }
  asked <- "A second launch asked for the window"
  if (!any(debug_hits(first_lines, asked))) {
    failures <- c(failures, sprintf("the first copy printed no `%s` line for %s",
                                    asked, what))
  }
  failures
}

# The outside URLs allowed to load in a frame, in order: by the navigation
# handler, since they may be frames, or by macOS's proxy delegate, which
# allows a frame itself.
smoke_allowed_outside <- function(lines) {
  pattern <- paste0("^\\[shinytauri\\] Allowed (outside navigation ",
                    "\\(may be a frame\\)|a frame navigation): ")
  sub(pattern, "", grep(pattern, lines, value = TRUE))
}

# The first time, in ms, of each mark, plus `app_page_finished` for the first
# app page that finished loading.
smoke_marks <- function(lines) {
  hit <- grep(MARK_PATTERN, lines, value = TRUE, perl = TRUE)
  name <- sub(MARK_PATTERN, "\\1", hit, perl = TRUE)
  ms <- as.numeric(sub(MARK_PATTERN, "\\2", hit, perl = TRUE))
  detail <- sub(MARK_PATTERN, "\\3", hit, perl = TRUE)
  first <- !duplicated(name)
  marks <- ms[first]
  names(marks) <- name[first]
  app <- which(name == "page_finished" & grepl(APP_PAGE_PATTERN, detail))
  if (length(app) > 0L) {
    marks[["app_page_finished"]] <- ms[[app[[1]]]]
  }
  marks
}

# The window titles the pages set.
smoke_titles <- function(lines) {
  debug_values(lines, "title ")
}

# The first window title that matches `pattern`, or NULL.
smoke_ready_title <- function(lines, pattern) {
  titles <- smoke_titles(lines)
  hit <- titles[grepl(pattern, titles, perl = TRUE)]
  if (length(hit) == 0L) NULL else hit[[1]]
}

# The pages a suite run must load, in order: the launcher; then for
# each of the `answers` (SHINYTAURI_ANSWERS, JSON text, or NULL),
# `app:<appId>` for a `select_app` and the launcher for a
# `back_to_launcher`, while a prompt's answer loads no page; `app:`, any
# app, for a `click` when no answer loads a page; and the launcher after a
# `key`.
smoke_expected_pages <- function(answers, click, key) {
  pages <- "launcher"
  actions <- if (!is.null(answers)) {
    jsonlite::fromJSON(answers, simplifyVector = FALSE)
  }
  for (action in actions) {
    if (identical(action$type, "select_app")) {
      pages <- c(pages, paste0("app:", action$appId))
    } else if (identical(action$type, "back_to_launcher")) {
      pages <- c(pages, "launcher")
    }
  }
  if (click && length(pages) == 1L) pages <- c(pages, "app:")
  if (key) pages <- c(pages, "launcher")
  pages
}

# The kind of each page that finished loading, in order: `launcher`, or
# `app:<id>` for a suite's shinylive app's folder and `app:` for the
# loopback root. Other pages, the lifecycle page among them, are left out,
# and so is a kind the same as the one before it: a page that finished
# loading twice.
smoke_page_kinds <- function(lines) {
  urls <- smoke_page_urls(lines)
  app <- grepl(APP_PAGE_PATTERN, urls)
  kinds <- rep(NA_character_, length(urls))
  kinds[grepl(LAUNCHER_PAGE_PATTERN, urls)] <- "launcher"
  folder <- sub(APP_PAGE_PATTERN, "\\1", urls[app])
  kinds[app] <- paste0("app:", sub("/$", "", folder))
  rle(kinds[!is.na(kinds)])$values
}

# How far the pages a suite run loaded have got through the `expected`
# ones: `done` once each has loaded in turn; `error`, why not, at the first
# page out of order, else NULL. An `app:` page, on either side, matches any
# app's: a click picks the first app, and an app served at the
# loopback root names none.
smoke_suite_progress <- function(lines, expected) {
  observed <- smoke_page_kinds(lines)
  fits <- function(seen, want) {
    seen == want ||
      (startsWith(seen, "app:") && startsWith(want, "app:") &&
         (seen == "app:" || want == "app:"))
  }
  for (i in seq_along(observed)) {
    if (i > length(expected) || !fits(observed[[i]], expected[[i]])) {
      return(list(done = FALSE,
                  error = smoke_pages_loaded(observed, expected)))
    }
  }
  list(done = length(observed) == length(expected), error = NULL)
}

# Why a suite run's pages are not the expected ones.
smoke_pages_loaded <- function(observed, expected) {
  sprintf("the pages loaded as %s, not %s",
          if (length(observed) == 0L) "nothing"
          else paste(observed, collapse = " > "),
          paste(expected, collapse = " > "))
}

# For a suite's click: the first window title that matches `pattern` once
# the launcher has finished loading, or NULL.
smoke_launcher_ready <- function(lines, pattern) {
  if (!any(grepl(LAUNCHER_PAGE_PATTERN, smoke_page_urls(lines)))) {
    return(NULL)
  }
  smoke_ready_title(lines, pattern)
}

# For --key: the title of the window to send the key to, or NULL until it
# is time. That is once every `expected` page but the last, the launcher
# the key goes back to, has loaded, and the last of them is an app page;
# the title is the last one logged since that page started loading, since
# a page may set its title before or after it finishes.
smoke_key_title <- function(lines, expected) {
  kinds <- smoke_page_kinds(lines)
  n <- length(kinds)
  if (n == 0L || n != length(expected) - 1L ||
      !startsWith(kinds[[n]], "app:")) {
    return(NULL)
  }
  finished <- smoke_page_marks(lines, "page_finished")
  app <- grepl(APP_PAGE_PATTERN, finished$url)
  at <- finished$at[app][[sum(app)]]
  url <- finished$url[app][[sum(app)]]
  started <- smoke_page_marks(lines, "page_started")
  began <- started$at[started$at < at & started$url == url]
  from <- if (length(began) > 0L) began[[length(began)]] else at
  titles <- smoke_titles(lines[seq_along(lines) > from])
  if (length(titles) == 0L) NULL else titles[[length(titles)]]
}

# `x` as a POSIX extended regular expression that matches it literally.
ere_quote <- function(x) {
  gsub("([][.(){}*+?|^$\\\\])", "\\\\\\1", x, perl = TRUE)
}

# How long, in s, each xdotool command may take.
CLICK_WAIT <- 10

# A function that runs xdotool with its arguments through `run`
# (processx::run), giving each command `wait` s. A command that cannot start
# answers as one that failed, with the reason as its stderr.
smoke_xdotool <- function(run, wait) {
  function(...) {
    tryCatch(
      run("xdotool", c(...), error_on_status = FALSE, timeout = wait),
      error = function(e) {
        list(status = NA_integer_, stdout = "", stderr = conditionMessage(e),
             timeout = FALSE)
      }
    )
  }
}

# The lines of `text`, trimmed, on one line.
smoke_one_line <- function(text) {
  paste(trimws(strsplit(text, "\n", fixed = TRUE)[[1]]), collapse = " ")
}

# The visible windows titled `title`, through `xdotool` (smoke_xdotool()),
# which waits up to `wait` s for one: `ids`, and `why` there is none, or
# NULL.
smoke_find_window <- function(xdotool, title, wait) {
  found <- xdotool("search", "--sync", "--onlyvisible", "--name",
                   paste0("^", ere_quote(title), "$"))
  ids <- grep("^[0-9]+$", trimws(strsplit(found$stdout, "\n")[[1]]),
              value = TRUE)
  why <- NULL
  if (length(ids) == 0L) {
    why <- if (isTRUE(found$timeout)) {
      sprintf("no visible window titled '%s' within %d s", title, wait)
    } else {
      "xdotool search failed"
    }
    if (nzchar(trimws(found$stderr))) {
      why <- paste0(why, ": ", smoke_one_line(found$stderr))
    }
  }
  list(ids = ids, why = why)
}

# Click once at `point` (x and y in pixels from the window's top-left
# corner) in the visible window titled `title`, with real mouse events on
# the X display the app runs on (xdotool warps the pointer there and sends
# an XTEST button press and release). A script's click() does not do:
# WebKitGTK drops a window that a script opens without a click. Returns
# `lines`, to log (the window, its geometry, the click point and where the
# pointer ended up), and `error`, why the click failed, or NULL. `run` is
# processx::run; tests replace it.
smoke_real_click <- function(title, point, wait = CLICK_WAIT,
                             run = processx::run) {
  xdotool <- smoke_xdotool(run, wait)
  found <- smoke_find_window(xdotool, title, wait)
  if (!is.null(found$why)) {
    return(list(lines = paste("SMOKE CLICK", found$why), error = found$why))
  }
  ids <- found$ids
  window <- ids[[1]]
  x <- format(point[["x"]], scientific = FALSE)
  y <- format(point[["y"]], scientific = FALSE)
  lines <- c(
    sprintf("SMOKE CLICK window %s titled '%s' (found: %s)", window, title,
            paste(ids, collapse = " ")),
    paste("SMOKE CLICK",
          smoke_one_line(xdotool("getwindowgeometry", window)$stdout))
  )
  # The move warps the pointer (XWarpPointer); the click, with no window, is
  # an XTEST button event; `click --window` would use XSendEvent, which GTK
  # ignores.
  clicked <- xdotool("mousemove", "--window", window, x, y,
                     "sleep", "0.2", "click", "1")
  lines <- c(
    lines,
    sprintf("SMOKE CLICK at %s,%s in window %s: exit %s", x, y, window,
            clicked$status),
    paste("SMOKE CLICK pointer after:",
          smoke_one_line(xdotool("getmouselocation")$stdout))
  )
  error <- NULL
  if (!identical(clicked$status, 0L)) {
    error <- sprintf("xdotool could not click (exit %s): %s", clicked$status,
                     smoke_one_line(clicked$stderr))
  }
  list(lines = lines, error = error)
}

# Press `keys` (xdotool key names, such as ctrl+l) once in the visible
# window titled `title`. xdotool gives the window the
# input focus, waiting until it has it, then sends the keys as XTEST events
# with no modifier held. `windowactivate` would need a window manager, which
# xvfb-run does not start, and `key --window` uses XSendEvent, which
# toolkits may ignore. Returns `lines`, to log, and `error`, why the key
# failed, or NULL, as smoke_real_click() does. `run` is processx::run;
# tests replace it.
smoke_real_key <- function(title, keys, wait = CLICK_WAIT,
                           run = processx::run) {
  xdotool <- smoke_xdotool(run, wait)
  found <- smoke_find_window(xdotool, title, wait)
  if (!is.null(found$why)) {
    return(list(lines = paste("SMOKE KEY", found$why), error = found$why))
  }
  window <- found$ids[[1]]
  lines <- sprintf("SMOKE KEY window %s titled '%s' (found: %s)", window,
                   title, paste(found$ids, collapse = " "))
  focused <- xdotool("windowfocus", "--sync", window)
  lines <- c(lines, sprintf("SMOKE KEY focus window %s: exit %s", window,
                            focused$status))
  if (!identical(focused$status, 0L)) {
    return(list(lines = lines, error = sprintf(
      "xdotool could not focus window %s (exit %s): %s", window,
      focused$status, smoke_one_line(focused$stderr)
    )))
  }
  pressed <- xdotool("key", "--clearmodifiers",
                     strsplit(trimws(keys), "[[:space:]]+")[[1]])
  lines <- c(lines, sprintf("SMOKE KEY %s in window %s: exit %s", keys,
                            window, pressed$status))
  error <- NULL
  if (!identical(pressed$status, 0L)) {
    error <- sprintf("xdotool could not press %s (exit %s): %s", keys,
                     pressed$status, smoke_one_line(pressed$stderr))
  }
  list(lines = lines, error = error)
}

# Which lines are the debug line of an `error`, `install_error` or
# `server_crashed` status.
smoke_error_hits <- function(lines) {
  prefixes <- paste0("[lifecycle] ", SMOKE_ERROR_PHASES, ": ")
  Reduce(`|`, lapply(prefixes, function(prefix) debug_hits(lines, prefix)))
}

# The messages of the `error`, `install_error` and `server_crashed`
# statuses. A message that spans lines gives its first line only.
smoke_errors <- function(lines) {
  sub("^\\[shinytauri\\] \\[lifecycle\\] [a-z_]+: ", "",
      lines[smoke_error_hits(lines)])
}

# Whether the phases of a lifecycle_next reply hold an error status.
smoke_has_error_phase <- function(phases) {
  any(phases %in% SMOKE_ERROR_PHASES)
}

# One row per lifecycle_next reply: its line's index in `lines`, `after`
# (NA for null), `seq`, `items`, `waited` (ms), `phases` (a list of
# character vectors) and the page's `url`.
smoke_ipc_calls <- function(lines) {
  at <- grep(IPC_PATTERN, lines)
  parts <- regmatches(lines[at], regexec(IPC_PATTERN, lines[at]))
  field <- function(i) vapply(parts, `[[`, character(1), i + 1L)
  calls <- data.frame(
    line = at,
    # as.numeric() turns "null" into NA.
    after = suppressWarnings(as.numeric(field(1L))),
    seq = as.numeric(field(2L)),
    items = as.numeric(field(3L)),
    waited = as.numeric(field(4L)),
    url = field(6L),
    stringsAsFactors = FALSE
  )
  calls$phases <- strsplit(field(5L), ",", fixed = TRUE)
  calls[c("line", "after", "seq", "items", "waited", "phases", "url")]
}

# Whether the service workers were cleared before the first navigation to
# the app, with no failed clear.
smoke_sw_cleared <- function(lines) {
  cleared <- grep("^\\[shinytauri\\] service workers cleared in [0-9]+ms$",
                  lines)
  navigation <- which(debug_hits(lines, "mark app_navigation "))
  failed <- any(debug_hits(lines, "service worker clear failed"))
  length(cleared) > 0L && length(navigation) > 0L &&
    cleared[[1]] < navigation[[1]] && !failed
}

# Why no WebKit page process has `setting`, such as "NAME=value", in its
# environment, or NULL when every one has. `proc` is /proc; tests give another.
smoke_page_env <- function(setting, proc = "/proc") {
  # Both files hold texts that end in a zero. Another user's process, or one
  # that has just ended, gives nothing.
  texts <- function(dir, file) {
    path <- file.path(dir, file)
    bytes <- suppressWarnings(tryCatch({
      con <- file(path, "rb")
      on.exit(close(con))
      readBin(con, "raw", 1e6)
    }, error = function(e) raw()))
    bytes[bytes == as.raw(0)] <- as.raw(10)
    strsplit(rawToChar(bytes), "\n", fixed = TRUE)[[1]]
  }
  dirs <- list.files(proc, "^[0-9]+$", full.names = TRUE)
  pages <- dirs[vapply(dirs, function(dir) {
    any(grepl("WebKitWebProcess$", utils::head(texts(dir, "cmdline"), 1)))
  }, logical(1))]
  if (length(pages) == 0L) {
    return("--page-env found no WebKit page process")
  }
  without <- pages[!vapply(pages, function(dir) setting %in% texts(dir, "environ"),
                           logical(1))]
  if (length(without) > 0L) {
    paste0("WebKit's page process ", paste(basename(without), collapse = ", "),
           " has no ", setting)
  }
}

# The processes to signal to stop the app started as `pid`. In a Linux
# bundle that is the AppImage runtime's child: with APPIMAGE_EXTRACT_AND_RUN
# the runtime runs the app as its child and passes no signal on.
smoke_stop_pids <- function(pid, os, launch) {
  if (os != "linux" || launch != "bundle") {
    return(pid)
  }
  # ps exits with status 1 when there are no children.
  out <- suppressWarnings(
    system2("ps", c("-o", "pid=", "--ppid", pid), stdout = TRUE, stderr = FALSE)
  )
  children <- suppressWarnings(as.integer(trimws(out)))
  children <- children[!is.na(children)]
  if (length(children) == 0L) pid else children
}

# The command and environment that launch the bundle in <project>/dist, for
# processx.
smoke_bundle_command <- function(project, os) {
  conf <- jsonlite::read_json(
    file.path(project, "src-tauri", "tauri.conf.json")
  )
  dist <- file.path(project, "dist")
  if (os == "mac") {
    command <- file.path(dist, paste0(conf$productName, ".app"), "Contents",
                         "MacOS", conf$mainBinaryName)
    if (!file.exists(command)) {
      stop("No app bundle in ", dist, ": ", command, " is missing",
           call. = FALSE)
    }
    return(list(command = command, env = "current"))
  }
  if (os == "linux") {
    image <- list.files(dist, pattern = "\\.AppImage$", full.names = TRUE)
    if (length(image) != 1L) {
      stop("Expected one .AppImage in ", dist, ", found ", length(image),
           call. = FALSE)
    }
    return(list(command = image,
                env = c("current", APPIMAGE_EXTRACT_AND_RUN = "1")))
  }
  stop("Launching the installer is not supported; use --launch run",
       call. = FALSE)
}

# The bodies of the <script> elements without `src`, as one string.
inline_scripts <- function(html) {
  html <- paste(html, collapse = "\n")
  elements <- regmatches(
    html, gregexpr("(?i)<script\\b[^>]*>[\\s\\S]*?</script>", html, perl = TRUE)
  )[[1]]
  open_tags <- regmatches(elements, regexpr("^[^>]*>", elements))
  inline <- elements[!grepl("(?i)\\ssrc\\s*=", open_tags, perl = TRUE)]
  bodies <- sub("(?i)^<script\\b[^>]*>", "", inline, perl = TRUE)
  bodies <- sub("(?i)</script>$", "", bodies, perl = TRUE)
  paste(bodies, collapse = "\n")
}

# The ids of the processes that run an app's backend: an R launch, whose
# command line runs `shiny::runApp(`, or a Python one, `-m shiny run`. On
# Windows, every Rscript.exe and Rterm.exe too: Rscript.exe runs R in its
# own process (R's src/unix/Rscript.c calls AppMain), so this script's own R
# always counts. `processes` lists them; tests replace it. With `within`, on
# macOS and Linux only command lines that hold one of these folders, followed
# by `/`, count, so that R and Python from other work on the machine are
# neither reported nor killed; Windows ignores it. smoke_r_left_within()
# gives the folders in each spelling a command line uses.
smoke_r_left <- function(windows = .Platform$OS.type == "windows",
                         processes = smoke_processes, within = NULL) {
  out <- processes(windows)
  backend <- function(command) {
    grepl("shiny::runApp(", command, fixed = TRUE, useBytes = TRUE) |
      grepl("-m shiny run", command, fixed = TRUE, useBytes = TRUE)
  }
  if (windows) {
    fields <- strsplit(out, "\t", fixed = TRUE, useBytes = TRUE)
    ids <- suppressWarnings(as.integer(vapply(fields, `[`, character(1), 1L)))
    name <- vapply(fields, `[`, character(1), 2L)
    command <- vapply(fields, function(f) paste(f[-(1:2)], collapse = "\t"),
                      character(1))
    # Byte matches: PowerShell writes in the console's code page, which need
    # not be valid in R's encoding.
    hit <- !is.na(ids) &
      (grepl("^(rscript|rterm)\\.exe$", name, ignore.case = TRUE,
             useBytes = TRUE) |
         backend(command))
    return(ids[hit])
  }
  hit <- backend(out)
  if (!is.null(within)) {
    names_one <- lapply(paste0(within, "/"), function(dir) {
      grepl(dir, out, fixed = TRUE, useBytes = TRUE)
    })
    hit <- hit & Reduce(`|`, names_one, rep(FALSE, length(out)))
  }
  as.integer(sub("^\\s*([0-9]+).*$", "\\1", out[hit]))
}

# Whether the harness may kill a leftover R or Python. It may when the match
# was narrowed to the project (`within` is not NULL, and not Windows, which
# ignores it), so each process named the project. Otherwise the match took
# every R and Python Shiny backend (a Linux bundle) or every Rscript.exe and
# Rterm.exe (Windows), which on a developer's machine can be other work, so
# it kills only on CI, which holds nothing else.
smoke_may_kill <- function(within, windows,
                           ci = identical(Sys.getenv("CI"), "true")) {
  (!is.null(within) && !windows) || isTRUE(ci)
}

# The ways an R or Python of `project` names it on its command line: the
# project's full path, as written and with links resolved, each as it is
# (Python's `--app-dir`) and as R's `-e` code shows it (smoke_r_code_path()).
# A run's runtime and app are under `<project>/resources`, and a macOS
# bundle's under `<project>/dist`. A Linux bundle runs from the AppImage's
# own folder, which names no project, so it gets NULL: every R and Python
# counts.
smoke_r_left_within <- function(project, os, launch) {
  if (os == "linux" && launch == "bundle") {
    return(NULL)
  }
  dirs <- c(as.character(fs::path_abs(project)),
            normalizePath(project, mustWork = TRUE))
  unique(c(dirs, smoke_r_code_path(dirs)))
}

# `path` as `ps` shows it inside the wrapper's R launch on macOS and Linux.
# launch_code() in r_launch.rs turns `\` into `/` and writes `'` and `"` as
# `\'` and `\"`; Rscript runs R's `bin/R` shell script, which hands the `-e`
# code on to `exec/R` with each space as `~+~`. So `/w/smoke out/Bob's app`
# shows as `/w/smoke~+~out/Bob\'s~+~app`.
smoke_r_code_path <- function(path) {
  path <- gsub("\\", "/", path, fixed = TRUE)
  path <- gsub("'", "\\'", path, fixed = TRUE)
  path <- gsub('"', '\\"', path, fixed = TRUE)
  gsub(" ", "~+~", path, fixed = TRUE)
}

# Every process: on Windows one line each of its id, name and command line,
# split by tabs, the command line on one line; elsewhere `ps`'s id and
# arguments. The command lines are matched here, not in PowerShell, so the
# PowerShell that asks never matches its own filter.
smoke_processes <- function(windows) {
  if (windows) {
    script <- paste(
      "Get-CimInstance Win32_Process | ForEach-Object {",
      "[string]$_.ProcessId + [char]9 + $_.Name + [char]9 +",
      "($_.CommandLine -replace '\\s', ' ')",
      "}"
    )
    return(system2("powershell",
                   c("-NoProfile", "-Command", shQuote(script, type = "cmd")),
                   stdout = TRUE))
  }
  system2("ps", c("-Ao", "pid=,args="), stdout = TRUE)
}

# The settings the wrapper reads from `<project>/resources/shinytauri.json`'s
# `backend_config`, or an empty list.
smoke_backend_config <- function(project) {
  path <- file.path(project, "resources", "shinytauri.json")
  if (!file.exists(path)) {
    return(list())
  }
  backend <- jsonlite::read_json(path)$backend_config
  if (is.list(backend)) backend else list()
}

# The folder name the wrapper gives the app under `.shinytauri`:
# `backend_config.app_slug` when it can name a folder, else `default`.
smoke_app_slug <- function(backend) {
  slug <- backend$app_slug
  ok <- is.character(slug) && length(slug) == 1L &&
    !slug %in% c("", ".", "..") && grepl("^[A-Za-z0-9._-]+$", slug)
  if (ok) slug else "default"
}

# How long, in s, `<engine> info` may take, and each other engine command.
ENGINE_INFO_WAIT <- 15
ENGINE_WAIT <- 30

# The copy of `app` that a container smoke exports, made afresh in
# `<out>/src-<engine>/<app folder name>` with a `_shinytauri.yml` that names
# the engine, so the project, and a bundle made from it, use that engine. The engine is added to the app's own settings, which a
# suite needs, keeping every other key. The app's own folder stays as it
# is. Returns the copy.
smoke_container_app <- function(app, out, engine) {
  copy <- file.path(out, paste0("src-", engine), basename(app))
  unlink(copy, recursive = TRUE)
  fs::dir_copy(app, copy)
  yml <- file.path(copy, "_shinytauri.yml")
  config <- if (file.exists(yml)) yaml::read_yaml(yml)
  config$container$engine <- engine
  yaml::write_yaml(config, yml)
  copy
}

# The label the wrapper puts on each container it runs for the app `slug`.
smoke_container_label <- function(slug) {
  paste0("io.shinytauri.app=", slug)
}

# The lines an engine command printed, without blank ones, from
# processx::run's answer `res`, given ENGINE_WAIT s; a stop, with what the
# engine said on one line, when it failed.
smoke_engine_lines <- function(res) {
  if (isTRUE(res$timeout)) {
    stop("no answer within ", ENGINE_WAIT, " s", call. = FALSE)
  }
  lines <- function(text) {
    text <- trimws(strsplit(text, "\n", fixed = TRUE)[[1]])
    text[nzchar(text)]
  }
  if (!identical(res$status, 0L)) {
    said <- paste(lines(res$stderr), collapse = " ")
    stop(if (nzchar(said)) said else paste("exit status", res$status),
         call. = FALSE)
  }
  lines(res$stdout)
}

# The IDs of the containers, in any state, that carry the label of the app
# `slug`: every stop must leave none. For a launch that expects an
# error, NULL when no engine answers, because `engine` is not on the PATH or
# `<engine> info` fails, takes too long or cannot start: such a machine (the
# macOS runner has no engine; a Mac's Docker Desktop may not be running) can
# hold no container. While containers are listed, the listing is repeated
# every 0.5 s for up to `wait` s: a failure path's and the deadline's
# `rm -f` are started and not waited for, so the engine may
# still be removing a container when the app has exited. Stops, with the
# engine's message, when a listing fails.
smoke_container_left <- function(engine, slug, expect_error = FALSE, wait = 0) {
  if (expect_error) {
    if (!nzchar(Sys.which(engine))) {
      return(NULL)
    }
    info <- tryCatch(
      processx::run(engine, "info", error_on_status = FALSE,
                    timeout = ENGINE_INFO_WAIT),
      error = function(e) NULL
    )
    if (is.null(info) || isTRUE(info$timeout) ||
        !identical(info$status, 0L)) {
      return(NULL)
    }
  }
  until <- Sys.time() + wait
  repeat {
    listed <- processx::run(
      engine,
      c("ps", "-a", "-q", "--filter",
        paste0("label=", smoke_container_label(slug))),
      error_on_status = FALSE, timeout = ENGINE_WAIT
    )
    ids <- smoke_engine_lines(listed)
    if (length(ids) == 0L || Sys.time() >= until) return(ids)
    Sys.sleep(0.5)
  }
}

# Kill the running containers of the app `slug` with `<engine> kill`, as a
# crash would end them, and return their IDs. Stops, with the engine's
# message, when a command fails.
smoke_container_kill <- function(engine, slug) {
  running <- processx::run(
    engine,
    c("ps", "-q", "--filter", paste0("label=", smoke_container_label(slug)),
      "--filter", "status=running"),
    error_on_status = FALSE, timeout = ENGINE_WAIT
  )
  ids <- smoke_engine_lines(running)
  for (id in ids) {
    smoke_engine_lines(processx::run(engine, c("kill", id),
                                     error_on_status = FALSE,
                                     timeout = ENGINE_WAIT))
  }
  ids
}

# Delete the wrapper home `home` and make it again, empty, then write
# `prefs`, when given, as the app's preferences.json there. Returns the
# home's full path. Stops, deleting nothing, when the home holds one of the
# named folders in `keep`, such as the project.
smoke_fresh_home <- function(home, slug, prefs = NULL, keep = character()) {
  dir.create(home, recursive = TRUE, showWarnings = FALSE)
  # normalizePath() leaves a relative path that does not exist as it is.
  home <- normalizePath(home, mustWork = TRUE)
  for (what in names(keep)) {
    if (smoke_path_under(keep[[what]], home)) {
      stop("--home must be a folder of its own, not ", home, ", which holds ",
           what, call. = FALSE)
    }
  }
  unlink(home, recursive = TRUE)
  dir.create(home, recursive = TRUE)
  if (!is.null(prefs)) {
    app <- file.path(home, ".shinytauri", "apps", slug)
    dir.create(app, recursive = TRUE)
    writeLines(prefs, file.path(app, "preferences.json"))
  }
  home
}

# `path` as the runtime check compares it: without a leading `\\?\`, through
# normalizePath() with `/` separators, and without a trailing `/`.
smoke_compare_path <- function(path) {
  verbatim <- startsWith(path, "\\\\?\\")
  path[verbatim] <- substring(path[verbatim], 5L)
  sub("/+$", "", normalizePath(path, winslash = "/", mustWork = FALSE))
}

# Whether `path` is `root` or lies under it.
smoke_path_under <- function(path, root) {
  path <- smoke_compare_path(path)
  root <- smoke_compare_path(root)
  path == root || startsWith(path, paste0(root, "/"))
}

# The home folder the wrapper uses when SHINYTAURI_HOME is not set: Rust's
# std::env::home_dir() reads USERPROFILE on Windows and HOME elsewhere. R's
# `~` is the Documents folder on Windows.
smoke_real_home <- function(os) {
  Sys.getenv(if (os == "win") "USERPROFILE" else "HOME")
}

# The folders a bundled or downloaded runtime may come from: the project
# and the smoke home; for a bundle launch, which keeps the real home, its
# `.shinytauri/runtimes`; and for a Linux one, the folder the AppImage
# runtime extracts `image` into with APPIMAGE_EXTRACT_AND_RUN, which it
# deletes when the app ends.
smoke_runtime_roots <- function(project, home, launch, os, image = NULL) {
  roots <- c(project, home)
  if (launch == "bundle") {
    roots <- c(roots, file.path(smoke_real_home(os), ".shinytauri", "runtimes"))
    if (os == "linux") {
      roots <- c(roots, file.path(
        Sys.getenv("TMPDIR", unset = "/tmp"),
        paste0("appimage_extracted_", unname(tools::md5sum(image)))
      ))
    }
  }
  roots
}

# Why the runtime a `bundled` or `auto-download` launch found does not
# count, or NULL: it must lie under one of `roots`, or a system R or Python
# could pass the run. A bundled runtime's status holds no full path, so its
# DEBUG line gives it. Other strategies are not checked.
smoke_runtime_from <- function(lines, strategy, roots) {
  prefixes <- if (identical(strategy, "bundled")) {
    c("Found bundled R: ", "Found bundled Python: ")
  } else if (identical(strategy, "auto-download")) {
    paste0("[lifecycle] runtime_found: ", c("Found R: ", "Found Python: "))
  }
  if (is.null(prefixes)) {
    return(NULL)
  }
  prefixes <- paste0("[shinytauri] ", prefixes)
  path <- NULL
  for (line in lines) {
    hit <- startsWith(line, prefixes)
    if (any(hit)) {
      path <- substring(line, nchar(prefixes[hit][[1]]) + 1L)
      break
    }
  }
  if (!is.null(path) &&
      any(vapply(roots, smoke_path_under, logical(1), path = path))) {
    return(NULL)
  }
  sprintf("runtime_found names %s, outside %s",
          if (is.null(path)) "nothing" else path, paste(roots, collapse = ", "))
}

# Why a bundle's file list changed between `before` and `after`, the files
# in the `.app` before and after a launch, or NULL.
smoke_bundle_changed <- function(before, after) {
  changed <- sort(union(setdiff(after, before), setdiff(before, after)))
  if (length(changed) == 0L) {
    return(NULL)
  }
  paste("the app bundle changed during the launch:",
        paste(utils::head(changed, 10L), collapse = ", "))
}
