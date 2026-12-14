# Build a demo app with export(), launch it, and check what the wrapper
# logs with SHINYTAURI_DEBUG=1.
#
# Usage, from the package root:
#
#   Rscript e2e-tests/smoke.R --strategy <strategy> [options]
#   Rscript e2e-tests/smoke.R --project <dir> [options]
#
# Options:
#   --strategy shinylive|system|bundled|auto-download|container
#                            the strategy to export with
#   --app <dir>              the app (default inst/demos/demo-single),
#                            exported as `Smoke <app> <strategy>`; a suite,
#                            whose _shinytauri.yml lists two or more apps,
#                            keeps its own name, which titles its launcher
#   --engine docker|podman   with --strategy container, the engine the app
#                            uses (default docker): the app is copied to
#                            <out>/src-<engine>/ with a _shinytauri.yml that
#                            names it
#   --project <dir>          use this generated project and skip the export
#   --launch bundle|run      the bundle in dist/ (default), or the bare binary
#                            that run_tauri_app() uses
#   --launches <n>           launch the same project n times in turn
#                            (default 1); later launches reuse the web data
#   --stop close|kill|early  stop the app as a user does (default), kill
#                            the wrapper outright, or send it SIGTERM 100 ms
#                            after its first line, while R starts and before
#                            the app page, and check that it exits with
#                            status 0 and leaves no R (macOS and Linux,
#                            --launch run, no --expect-*)
#   --kill-container         for a container project, kill the app's
#                            container after the app page and expect
#                            `server_crashed: The app's container stopped
#                            unexpectedly` within 30 s (--stop close only)
#   --probe-download         set SHINYTAURI_PROBE_DOWNLOAD=1, so the IPC
#                            probe clicks its downloadButton and its
#                            downloadLink, and wait, as for --expect-opened,
#                            until `Download finished: ` lines end with
#                            report.csv and link.csv (--launch run only)
#   --expect-title <regex>   a window title must match
#   --expect-error <regex>   pass when the message of an error,
#                            install_error or server_crashed status matches
#                            and reaches the page, instead of waiting for the
#                            app page
#   --expect-blocked <regex> a `Blocked navigation to <url>` URL must match
#   --expect-opened <regex>  a `Would open in the browser: <url>` URL must
#                            match; may repeat, and each must match; on
#                            Linux it needs --click-at
#   --expect-frame <regex>   an `Allowed outside navigation (may be a frame)`
#                            or `Allowed a frame navigation` URL must match;
#                            ignored on Windows, whose navigation hook sees
#                            no frames
#   --click-at <x>,<y>       on Linux, once a window title matches
#                            --expect-title, click once at x,y (pixels from
#                            the window's top-left corner) with a real mouse
#                            click through xdotool, and log `SMOKE CLICK`
#                            lines; in a suite, once the launcher has loaded
#                            too, to pick an app; ignored on macOS and Windows
#   --key <keys>             on Linux, for a suite: once the app page has
#                            loaded, press <keys> (xdotool key names, such
#                            as ctrl+l) once with real key events in the
#                            window titled as that page is, and log
#                            `SMOKE KEY` lines; the launcher must load again
#   --wait-line <regex>      keep the app running until it prints a line that
#                            matches, up to --timeout
#   --page-env <NAME=value>  on Linux, once the app has passed, WebKit's page
#                            process must have this in its environment
#   --expect-line <n>:<regex>
#                            launch n must print a line that matches; may
#                            repeat
#   --expect-no-line <n>:<regex>
#                            launch n must print no line that matches; may
#                            repeat
#   --expect-log <regex>     a line of the log files in the launch's home,
#                            <home>/.shinytauri/apps/*/logs/app-*.log, must
#                            match, read once the app has exited; may repeat
#                            (--launch run only)
#   --second-launch          start the same command with the same env twice
#                            more while the app runs: once at its first
#                            `[shinytauri] [lifecycle] ` line, before
#                            server_ready, and once after the pass, before
#                            the stop; each must exit with status 0 within
#                            10 s, printing a stdout line that ends `is
#                            already running.`, and the app must print `A
#                            second launch asked for the window` for each
#                            (--launch run on macOS or Linux)
#   --same-window-size       every launch must save the window size that
#                            launch 1 saved in window-state.json (--launch run
#                            and --launches 2 or more)
#   --wayland                on Linux, show the app on a Wayland display with
#                            no screen (weston's), where GTK draws the title
#                            bar itself, as on GNOME; the window must then be
#                            taller on the display than the size the app saves
#                            (--launch run only)
#   --home <dir>             the wrapper's home, SHINYTAURI_HOME (default
#                            <out>/<project folder>-home); deleted and made
#                            again before launch 1, and kept across launches
#   --answers <json>         SHINYTAURI_ANSWERS for launch 1 only: a JSON
#                            list of the page's lifecycle actions, given to
#                            the prompts in turn; in a suite, also the
#                            launcher's select_app and the app page's
#                            back_to_launcher
#   --prefs <json>           written as the app's preferences.json in the
#                            home before launch 1
#   --out <dir>              where projects and logs go (default smoke-out)
#   --timeout <s>            the limit for each launch (default 120)
#
# --home, --answers and --prefs need --launch run: an installed bundle reads
# neither variable, and keeps the real home. A --launch run also gets
# SHINYTAURI_QUIT_ANSWER=quit, so a close that would ask before quitting
# quits without the question.
#
# A suite run, a suite with --answers, --click-at or --key, passes once its
# pages have loaded in the order these give: the launcher, then each picked
# app's page (any app's for the click) and the launcher again after each
# back_to_launcher and after the key; a page out of that order fails it at
# once. Any other run passes once the app page has loaded.
#
# The title, blocked, opened and frame matches are looked for in every line
# of the launch, until 30 s after the app page, and so are --probe-download's
# two `Download finished: ` lines. A bundled or auto-download
# project's runtime must come from the project or the home (on a bundle
# launch, also from the real home's .shinytauri/runtimes or, on Linux, the
# AppImage's extraction folder), and on macOS a bundle launch must leave
# the .app's files as they were. A container project must leave no
# container with its label, io.shinytauri.app=<slug>, in any state, at
# most 10 s after the app exits; an --expect-error launch where no engine
# answers skips that check with a `SMOKE NOTE`. Each launch prints
# `SMOKE PASS <label> app_page_finished=<ms>ms` (then, for a container
# project, `container_image=<ms>ms` and `backend_ready=<ms>ms` when the log
# has those marks; `signal_before_window=yes` or `no` for --stop early) or
# `SMOKE FAIL <label>: <reason>`, writes its
# lines to <out>/<label>.log, and appends the verdict to
# $GITHUB_STEP_SUMMARY when that is set. The script quits with status 1
# after any failure.

pkgload::load_all(quiet = TRUE)
source(file.path("e2e-tests", "smoke-lib.R"))

EXPECT_WAIT <- 30        # s after the app page, for the expected matches
STOP_WAIT <- 15          # s for the app to exit once stopped
KILL_AFTER <- 5          # s between the pass and a --stop kill
EARLY_STOP <- 0.1        # s between the first line and a --stop early SIGTERM
R_EXIT_WAIT <- 5         # s for R to exit after the app
REMOVED_WAIT <- 10       # s for the engine to finish removing the app's containers
CRASH_WAIT <- 30         # s for server_crashed after the container is killed
LONG_POLL_HELD <- 20000  # ms; the empty reply after the error page's poll

os <- detect_current_platform()
opts <- smoke_args(commandArgs(trailingOnly = TRUE), os)
# WebKitGTK drops a window that a script opens without a click, so on Linux
# the link is clicked with a real mouse click (see the IPC probe's app.R),
# and a suite's launcher card too.
real_click <- !is.null(opts$click_at) && os == "linux"
if (os == "linux" && !is.null(opts$expect_opened) && is.null(opts$click_at)) {
  # WebKitGTK drops a window that a script opens without a click, so a page
  # that waits for a real click (the IPC probe) never opens its link.
  stop("--expect-opened on Linux needs --click-at: WebKitGTK drops a ",
       "window that a script opens without a click", call. = FALSE)
}

if (opts$launch == "bundle" &&
    (!is.null(opts$expect_opened) || !is.null(opts$expect_frame))) {
  # A bundle ignores SHINYTAURI_NO_OPEN, so it would open the browser.
  stop("--expect-opened and --expect-frame need --launch run", call. = FALSE)
}
if (opts$launch == "bundle" && opts$probe_download) {
  # The variable reaches the probe's R only through the bare binary's run.
  stop("--probe-download needs --launch run", call. = FALSE)
}
if (opts$launch == "bundle" && !is.null(opts$expect_log)) {
  # A bundle keeps the real home, and writes its log file there.
  stop("--expect-log needs --launch run", call. = FALSE)
}
if (opts$second_launch && (opts$launch != "run" || os == "win")) {
  # The second copies share the first's home only on a run, and Windows'
  # second launch is not checked here.
  stop("--second-launch needs --launch run on macOS or Linux", call. = FALSE)
}
smoke_launch_check(opts)
expects <- c(opts$expect_title, opts$expect_error, opts$expect_blocked,
             opts$expect_opened, opts$expect_frame, opts$wait_line,
             opts$expect_line, opts$expect_no_line, opts$expect_log)
if (opts$stop == "early" &&
    (opts$launch != "run" || os == "win" || length(expects) > 0L ||
       opts$second_launch)) {
  # Only the wrapper itself handles SIGTERM: a Linux bundle's AppImage
  # runtime passes none on, and Windows has none. The app page never loads.
  stop("--stop early needs --launch run on macOS or Linux, and no ",
       "--expect-* or --second-launch", call. = FALSE)
}

dir.create(opts$out, recursive = TRUE, showWarnings = FALSE)
out <- normalizePath(opts$out)

# The verdict line, printed and added to the step summary.
report <- function(line) {
  cat(line, "\n", sep = "")
  summary <- Sys.getenv("GITHUB_STEP_SUMMARY")
  if (nzchar(summary)) {
    cat(line, "\n", sep = "", file = summary, append = TRUE)
  }
}

label_for <- function(project, i) {
  paste0(
    os, "-", basename(dirname(project)), "-", opts$launch,
    if (!is.null(opts$expect_error)) "-error",
    if (opts$stop == "kill") "-kill",
    if (opts$stop == "early") "-early",
    if (opts$kill_container) "-kill-container",
    # Each run's log apart from the plain run's of the same project.
    if (opts$second_launch) "-second-launch",
    if (opts$probe_download) "-download",
    if (opts$wayland) "-wayland",
    if (opts$launches > 1) paste0("-", i)
  )
}

# --- The project ----------------------------------------------------------

if (is.null(opts$project)) {
  dest <- file.path(out, paste0(basename(opts$app), "-", opts$strategy))
  project <- file.path(dest, "tauri-app")
  # A suite keeps its own name, which titles its launcher, so
  # it is given none.
  app_name <- smoke_app_name(opts$app, opts$strategy)
  if (!dir.exists(project)) {
    # A container app names its engine in its _shinytauri.yml, which a
    # copy gets, so the bundle carries it too.
    app <- if (opts$strategy == "container") {
      smoke_container_app(opts$app, out, opts$engine)
    } else {
      opts$app
    }
    export(app, dest,
           app_name = if (!smoke_is_suite(opts$app)) app_name,
           runtime_strategy = opts$strategy, overwrite = TRUE, verbose = TRUE)
  }
  # Only this app's bundles, though apps share one target folder.
  entries <- list.files(file.path(project, "dist"))
  stray <- entries[!startsWith(entries, app_name)]
  if (length(entries) == 0L || length(stray) > 0L) {
    report(sprintf(
      "SMOKE FAIL %s: dist/ should hold only bundles named %s, and holds %s",
      label_for(project, 1L), app_name,
      if (length(entries) == 0L) "nothing" else paste(entries, collapse = ", ")
    ))
    quit(status = 1)
  }
} else {
  project <- normalizePath(opts$project, mustWork = TRUE)
}

# A suite run passes on the order its pages load in, which the answers,
# the click and the key give.
suite_run <- smoke_suite_project(project) &&
  (!is.null(opts$answers) || !is.null(opts$click_at) || !is.null(opts$key))
expected <- if (suite_run) {
  smoke_expected_pages(opts$answers, !is.null(opts$click_at),
                       !is.null(opts$key))
}

# The command is the same for every launch, so it is built once.
cmd <- if (opts$launch == "run") {
  tauri_app_command(project)
} else {
  smoke_bundle_command(project, os)
}

# The R-left check counts only R and Python that name this project, where
# their command lines do: other work on the machine may run Shiny apps too,
# and the check kills what it counts.
r_within <- smoke_r_left_within(project, os, opts$launch)

# --- The home and the runtime ---------------------------------------------

backend <- smoke_backend_config(project)
# A container project's engine and app slug, which name and label its
# containers; NULL for any other backend.
container <- if (identical(backend$runtime_strategy, "container")) {
  list(engine = if (is.null(backend$container_engine)) "docker"
                else backend$container_engine,
       slug = smoke_app_slug(backend))
}
if (opts$kill_container && is.null(container)) {
  # Otherwise the launch would pass with no container killed.
  stop("--kill-container needs a container project", call. = FALSE)
}
# A bundle keeps the real home; a run gets a fresh one, named after the
# project's folder so that every launch of the invocation shares it.
home <- NULL
if (opts$launch == "run") {
  home <- opts$home
  if (is.null(home)) {
    home <- file.path(out, paste0(basename(dirname(project)), "-home"))
  }
  home <- smoke_fresh_home(
    home, smoke_app_slug(backend), opts$prefs,
    keep = c("the working folder" = getwd(),
             "the home folder" = smoke_real_home(os),
             "the project" = project)
  )
}
# The AppImage's extraction folder is gone once the app ends, so its MD5 is
# taken before the launch.
image <- if (os == "linux" && opts$launch == "bundle") cmd$command
roots <- smoke_runtime_roots(project, home, opts$launch, os, image)
# The .app a macOS bundle launch runs, whose files must not change.
app_bundle <- if (os == "mac" && opts$launch == "bundle") {
  dirname(dirname(dirname(cmd$command)))
}
bundle_files <- function() {
  list.files(app_bundle, recursive = TRUE, all.files = TRUE,
             include.dirs = TRUE, no.. = TRUE)
}

# --- Reading the app's output ---------------------------------------------

# Read what the app printed within `wait_ms`, echo it, and keep it in `log`.
read_more <- function(p, log, wait_ms = 500) {
  if (!p$is_incomplete_output()) {
    # The output has ended, and polling it would return at once.
    Sys.sleep(wait_ms / 1000)
    return(invisible())
  }
  p$poll_io(wait_ms)
  new <- sub("\r$", "", p$read_output_lines())
  if (opts$wayland) {
    # libwayland prints every request; only the window's sizes are read.
    new <- smoke_split_wayland(new)
    new <- new[!smoke_is_wayland_line(new) | grepl(WAYLAND_GEOMETRY, new)]
  }
  if (length(new) > 0L) {
    writeLines(new)
    log$lines <- c(log$lines, new)
  }
}

# Keep reading for `seconds`.
read_for <- function(p, log, seconds) {
  until <- Sys.time() + seconds
  while (Sys.time() < until) read_more(p, log)
}

# Wait up to `seconds` for the app to exit and its output to end. Returns
# whether it exited.
wait_exit <- function(p, log, seconds) {
  until <- Sys.time() + seconds
  while ((p$is_alive() || p$is_incomplete_output()) && Sys.time() < until) {
    read_more(p, log, 200)
  }
  !p$is_alive()
}

# The exit status of an app that has exited, as text.
exit_status <- function(p) {
  status <- p$get_exit_status()
  if (is.null(status)) "unknown" else as.character(status)
}

# The titles, blocked URLs, opened URLs, frames and lines that were asked for
# and not seen yet: each option with a pattern that matched nothing, and the
# pattern when the option may repeat; and --probe-download with each file
# not downloaded yet.
missing_matches <- function(lines) {
  wanted <- list(
    "--expect-title" = list(opts$expect_title, smoke_titles(lines)),
    "--expect-blocked" = list(opts$expect_blocked,
                              debug_values(lines, "Blocked navigation to ")),
    "--expect-opened" = list(opts$expect_opened, smoke_opened(lines)),
    # Windows' navigation hook sees no frames.
    "--expect-frame" = list(if (os != "win") opts$expect_frame,
                            smoke_allowed_outside(lines)),
    "--wait-line" = list(opts$wait_line, lines)
  )
  missing <- character(0)
  for (flag in names(wanted)) {
    patterns <- wanted[[flag]][[1]]
    seen <- vapply(patterns, function(pattern) {
      any(grepl(pattern, wanted[[flag]][[2]], perl = TRUE))
    }, logical(1))
    named <- if (length(patterns) > 1L) paste(flag, patterns) else flag
    missing <- c(missing, named[!seen])
  }
  if (opts$probe_download) {
    files <- smoke_downloads_missing(lines)
    if (length(files) > 0L) missing <- c(missing, paste("--probe-download", files))
  }
  missing
}

# How far a lifecycle error (an error, install_error or server_crashed
# status) has got: 0, no matching error; 1, the error; 2, the page received
# it; 3, the page's next long poll held and answered empty (LONG_POLL).
error_stage <- function(lines) {
  errors <- which(smoke_error_hits(lines))
  hit <- errors[grepl(opts$expect_error, smoke_errors(lines[errors]),
                      perl = TRUE)]
  if (length(hit) == 0L) return(0L)
  calls <- smoke_ipc_calls(lines)
  has_error <- vapply(calls$phases, smoke_has_error_phase, logical(1))
  got <- calls[calls$line > hit[[1]] & has_error &
                 smoke_is_lifecycle_url(calls$url), ]
  if (nrow(got) == 0L) return(1L)
  held <- calls[calls$line > got$line[[1]] & calls$url == got$url[[1]] &
                  calls$items == 0 & calls$waited >= LONG_POLL_HELD, ]
  if (nrow(held) == 0L) 2L else 3L
}

ERROR_STAGES <- c(
  "no lifecycle error matched --expect-error",
  "the page never received the error",
  "the page's next long poll did not hold and answer empty"
)

# Log the lines of a real click or key, `input` from smoke_real_click() or
# smoke_real_key(), and return why it failed, or NULL.
real_input <- function(log, input, what) {
  writeLines(input$lines)
  log$lines <- c(log$lines, input$lines)
  if (!is.null(input$error)) paste("the real", what, "failed:", input$error)
}

# Read until the launch passes, and return NULL, or until it fails, and
# return why. `until` ends the wait: --timeout after the launch.
wait_for_pass <- function(p, log, until) {
  app_seen <- NULL
  clicked <- FALSE
  keyed <- FALSE
  repeat {
    read_more(p, log)
    lines <- log$lines
    if (!is.null(opts$expect_error)) {
      stage <- error_stage(lines)
      if (stage == 3L) return(NULL)
      why <- ERROR_STAGES[[stage + 1L]]
    } else {
      if (suite_run) {
        progress <- smoke_suite_progress(lines, expected)
        if (!is.null(progress$error)) return(progress$error)
        # The click picks an app once the launcher has loaded with the
        # title asked for; the key goes back to it from the app page.
        ready <- if (real_click && !clicked) {
          smoke_launcher_ready(lines, opts$expect_title)
        }
        if (!is.null(ready)) {
          clicked <- TRUE
          failed <- real_input(log, smoke_real_click(ready, opts$click_at),
                               "click")
          if (!is.null(failed)) return(failed)
        }
        title <- if (!is.null(opts$key) && !keyed) {
          smoke_key_title(lines, expected)
        }
        if (!is.null(title)) {
          keyed <- TRUE
          failed <- real_input(log, smoke_real_key(title, opts$key), "key")
          if (!is.null(failed)) return(failed)
        }
        arrived <- progress$done
      } else {
        arrived <- !is.null(smoke_app_page(lines))
      }
      if (is.null(app_seen) && arrived) {
        app_seen <- Sys.time()
      }
      if (!is.null(app_seen)) {
        if (!smoke_sw_cleared(lines)) {
          return(paste("the service workers were not cleared before the",
                       "app navigation"))
        }
        # A single app's click: the title says the page is ready, and the
        # link script, which a page gets before its own scripts run, is in
        # place.
        ready <- if (real_click && !clicked && !suite_run) {
          smoke_ready_title(lines, opts$expect_title)
        }
        if (!is.null(ready)) {
          clicked <- TRUE
          failed <- real_input(log, smoke_real_click(ready, opts$click_at),
                               "click")
          if (!is.null(failed)) return(failed)
        }
        missing <- missing_matches(lines)
        if (length(missing) == 0L) return(NULL)
        # What --wait-line waits for may take the whole --timeout.
        if (Sys.time() > app_seen + EXPECT_WAIT &&
            !identical(missing, "--wait-line")) {
          return(sprintf("no match within %d s of the app page for %s",
                         EXPECT_WAIT, paste(missing, collapse = ", ")))
        }
        why <- paste("no match for", paste(missing, collapse = ", "))
      } else if (suite_run) {
        why <- smoke_pages_loaded(smoke_page_kinds(lines), expected)
      } else {
        why <- "no app page"
      }
    }
    if (!p$is_alive()) {
      wait_exit(p, log, 2)
      return(sprintf("the app exited with status %s first: %s",
                     exit_status(p), why))
    }
    if (Sys.time() > until) {
      return(sprintf("%s within %d s", why, opts$timeout))
    }
  }
}

# Stop the app as --stop says. Returns NULL, or why the stop failed.
stop_app <- function(p, log) {
  pid <- p$get_pid()
  if (opts$stop == "kill") {
    read_for(p, log, KILL_AFTER)
    if (os == "win") {
      system2("taskkill", c("/F", "/PID", pid))
    } else {
      tools::pskill(smoke_stop_pids(pid, os, opts$launch), tools::SIGKILL)
    }
    wait_exit(p, log, STOP_WAIT)
    return(NULL)
  }
  if (os == "win") {
    # Without /F, taskkill closes the window.
    system2("taskkill", c("/PID", pid))
  } else {
    tools::pskill(smoke_stop_pids(pid, os, opts$launch), tools::SIGTERM)
  }
  if (!wait_exit(p, log, STOP_WAIT)) {
    return(sprintf("the app did not exit within %d s of the close", STOP_WAIT))
  }
  if (!identical(p$get_exit_status(), 0L)) {
    return(sprintf("the app exited with status %s after the close",
                   exit_status(p)))
  }
  NULL
}

# `text` on one line, for a verdict.
one_line <- function(text) {
  gsub("\\s*\n\\s*", " ", trimws(text))
}

# Kill the app's container after the app page, as a crash would end it, and
# wait for the wrapper to report the crash. Returns NULL, or why it
# failed.
kill_container <- function(p, log) {
  seen <- length(log$lines)
  killed <- tryCatch(smoke_container_kill(container$engine, container$slug),
                     error = function(e) e)
  if (inherits(killed, "error")) {
    return(paste("could not kill the container:",
                 one_line(conditionMessage(killed))))
  }
  if (length(killed) == 0L) {
    return(paste("no running container with label",
                 smoke_container_label(container$slug), "to kill"))
  }
  note <- paste("SMOKE KILL", container$engine, "kill",
                paste(killed, collapse = " "))
  writeLines(note)
  log$lines <- c(log$lines, note)
  until <- Sys.time() + CRASH_WAIT
  repeat {
    read_more(p, log)
    since <- log$lines[seq_along(log$lines) > seen]
    if (any(grepl(
      "\\[lifecycle\\] server_crashed: The app's container stopped unexpectedly",
      since,
      perl = TRUE
    ))) {
      return(NULL)
    }
    if (Sys.time() > until) {
      return("no server_crashed after the container was killed")
    }
  }
}

# Send SIGTERM soon after the wrapper starts, and check that it still stops
# R and exits with status 0. Returns NULL, or why it failed. The time
# counts from the wrapper's first line, `mark main_start`, not from the
# launch: the first launch of a new binary can take longer than that to
# reach the wrapper's code, and before it no handler can run.
stop_early <- function(p, log) {
  until <- Sys.time() + opts$timeout
  while (!any(debug_hits(log$lines, "mark main_start "))) {
    if (!p$is_alive()) {
      return(sprintf("the app exited with status %s before its first line",
                     exit_status(p)))
    }
    if (Sys.time() > until) {
      return(sprintf("no mark main_start within %d s", opts$timeout))
    }
    read_more(p, log, 20)
  }
  Sys.sleep(EARLY_STOP)
  tools::pskill(p$get_pid(), tools::SIGTERM)
  if (!wait_exit(p, log, STOP_WAIT)) {
    return(sprintf("the app did not exit within %d s of the SIGTERM",
                   STOP_WAIT))
  }
  if (!identical(p$get_exit_status(), 0L)) {
    return(sprintf("the app exited with status %s after the SIGTERM",
                   exit_status(p)))
  }
  NULL
}

# Start a second copy of the app, `label` "early" or "late", with the
# app's command and `env`, and give it up to SECOND_LAUNCH_WAIT to exit and
# the app to print that it asked for the window, reading the app's output
# meanwhile. Its lines join the log as `SMOKE
# SECOND` lines. Returns NULL, or why it failed.
second_launch <- function(p, log, env, label) {
  seen <- length(log$lines)
  tag <- paste0("SMOKE SECOND ", label, ":")
  note <- function(text) {
    writeLines(text)
    log$lines <- c(log$lines, text)
  }
  note(paste(tag, "started"))
  q <- processx::process$new(cmd$command, env = env, stdout = "|",
                             stderr = "|", cleanup_tree = TRUE)
  said <- character(0)
  until <- Sys.time() + SECOND_LAUNCH_WAIT
  asked <- function() {
    since <- log$lines[seq_along(log$lines) > seen]
    any(debug_hits(since, "A second launch asked for the window"))
  }
  repeat {
    read_more(p, log, 100)
    out <- sub("\r$", "", q$read_output_lines())
    if (length(out) > 0L) {
      said <- c(said, out)
      note(paste(tag, "stdout", out))
    }
    err <- sub("\r$", "", q$read_error_lines())
    if (length(err) > 0L) note(paste(tag, "stderr", err))
    ended <- !q$is_alive() && !q$is_incomplete_output() &&
      !q$is_incomplete_error()
    if ((ended && asked()) || Sys.time() > until) break
  }
  status <- NULL
  if (q$is_alive()) {
    q$kill_tree()
    note(paste(tag, "still running; killed"))
  } else {
    status <- q$get_exit_status()
    note(paste(tag, "exited with status", status))
  }
  failed <- smoke_second_launch_failures(
    status, said, log$lines[seq_along(log$lines) > seen], label
  )
  if (length(failed) > 0L) failed
}

# The early second launch: once the app prints its first `[lifecycle]`
# line, while R starts and before server_ready. Returns NULL,
# or why it failed; an app that ends first is left to wait_for_pass().
second_launch_early <- function(p, log, env, until) {
  repeat {
    lines <- log$lines
    if (any(debug_hits(lines, "[lifecycle] server_ready")) ||
        !is.null(smoke_app_page(lines))) {
      return("the app was ready before the early second launch could start")
    }
    if (any(debug_hits(lines, "[lifecycle] "))) {
      return(second_launch(p, log, env, "early"))
    }
    if (!p$is_alive() && !p$is_incomplete_output()) return(NULL)
    if (Sys.time() > until) {
      return(sprintf("no [lifecycle] line within %d s for the early second launch",
                     opts$timeout))
    }
    read_more(p, log, 20)
  }
}

# The R processes started since `before` that are still running after up to
# `seconds`.
r_left <- function(before, seconds) {
  until <- Sys.time() + seconds
  repeat {
    left <- setdiff(smoke_r_left(within = r_within), before)
    if (length(left) == 0L || Sys.time() > until) return(left)
    Sys.sleep(0.5)
  }
}

# Launch 1's saved window size, `first$size`, for --same-window-size.
first <- new.env()

# Starts a Wayland display with no screen. Gives its process, the folder that
# holds its socket and log, and the variables that show the app on it and make
# libwayland print what the app says to it.
start_wayland <- function() {
  dir <- tempfile("wayland-")
  dir.create(dir, mode = "0700")
  log <- file.path(dir, "weston.log")
  p <- processx::process$new(
    "weston",
    c("--backend=headless-backend.so", "--use-pixman", "--socket=smoke",
      "--width=1400", "--height=1100", "--idle-time=0"),
    env = c("current", XDG_RUNTIME_DIR = dir), stdout = log, stderr = "2>&1",
    cleanup_tree = TRUE
  )
  socket <- file.path(dir, "smoke")
  until <- Sys.time() + 10
  while (!file.exists(socket)) {
    if (!p$is_alive() || Sys.time() > until) {
      p$kill_tree()
      stop("weston opened no Wayland display:\n",
           paste(readLines(log, warn = FALSE), collapse = "\n"), call. = FALSE)
    }
    Sys.sleep(0.1)
  }
  list(process = p, dir = dir,
       env = c(GDK_BACKEND = "wayland", WAYLAND_DISPLAY = socket,
               WAYLAND_DEBUG = "client"))
}

# --- One launch -------------------------------------------------------------

launch <- function(i) {
  label <- label_for(project, i)
  if (opts$launch == "run") {
    jsonlite::write_json(
      list(command = cmd$command,
           resources = cmd$env[["SHINYTAURI_RESOURCES"]]),
      file.path(out, paste0(label, ".command.json")),
      auto_unbox = TRUE, pretty = TRUE
    )
  }

  # R processes that were already running are not this launch's.
  r_before <- smoke_r_left(within = r_within)
  if (os == "win" && length(r_before) == 0L) {
    # This script's own Rscript.exe always matches, so an empty answer means
    # the query broke and every later check would pass without a word.
    report(sprintf(
      "SMOKE FAIL %s: the R-left check sees no R, not even this script's (the process list has %d lines)",
      label, length(smoke_processes(TRUE))
    ))
    return(FALSE)
  }
  files_before <- if (!is.null(app_bundle)) bundle_files()
  log <- new.env()
  log$lines <- character(0)
  cat("SMOKE START ", label, ": ", cmd$command, "\n", sep = "")
  # A --second-launch copy gets the same env.
  env <- c(cmd$env, SHINYTAURI_DEBUG = "1", SHINYTAURI_NO_OPEN = "1",
           if (!is.null(home)) c(SHINYTAURI_HOME = home),
           # A close that would ask before quitting quits; only the bare
           # binary of a run reads it.
           if (opts$launch == "run") c(SHINYTAURI_QUIT_ANSWER = "quit"),
           # Later launches get no answers: saved preferences must do.
           if (i == 1L && !is.null(opts$answers)) {
             c(SHINYTAURI_ANSWERS = opts$answers)
           },
           # The IPC probe clicks its download controls.
           if (opts$probe_download) c(SHINYTAURI_PROBE_DOWNLOAD = "1"),
           if (opts$wayland) wayland$env)
  p <- processx::process$new(cmd$command, env = env, stdout = "|",
                             stderr = "2>&1", cleanup_tree = TRUE)

  early <- NULL
  if (opts$stop == "early") {
    failures <- stop_early(p, log)
  } else {
    until <- Sys.time() + opts$timeout
    if (opts$second_launch) early <- second_launch_early(p, log, env, until)
    failures <- wait_for_pass(p, log, until)
    if (is.null(failures) && opts$second_launch) {
      # Before the stop: once the app has exited, the copy would take the
      # lock itself.
      failures <- second_launch(p, log, env, "late")
    }
    if (is.null(failures) && !is.null(opts$page_env)) {
      failures <- smoke_page_env(opts$page_env)
    }
    if (is.null(failures) && opts$kill_container) {
      failures <- kill_container(p, log)
    }
    if (p$is_alive()) {
      stopped <- stop_app(p, log)
      # Only the verdict of a launch that passed depends on its stop.
      if (is.null(failures)) failures <- stopped
    }
  }
  failures <- c(early, failures)
  if (p$is_alive()) {
    p$kill_tree()
    wait_exit(p, log, 2)
  }
  lines <- log$lines

  if (!is.null(opts$expect_opened) || !is.null(opts$expect_frame)) {
    # The main frame must never load the outside addresses.
    outside <- c(opts$expect_opened, opts$expect_frame)
    urls <- smoke_page_urls(lines)
    loaded <- urls[Reduce(`|`, lapply(outside, grepl, urls, perl = TRUE))]
    if (length(loaded) > 0L) {
      failures <- c(failures, paste("the main frame loaded",
                                    paste(loaded, collapse = ", ")))
    }
  }
  ready <- any(debug_hits(lines, "mark backend_ready "))
  # A suite marks backend_ready only for a native or container pick, so a suite run passes on the pages it loads instead.
  if (opts$stop != "early" && is.null(opts$expect_error) && !suite_run &&
      !ready) {
    failures <- c(failures, "the log has no mark backend_ready")
  }
  if (!is.null(opts$expect_error) && ready) {
    failures <- c(failures,
                  "the log has mark backend_ready, but the app must not start")
  }
  # An expected error or an early stop can come before any runtime is found.
  if (opts$stop != "early" && is.null(opts$expect_error)) {
    failures <- c(failures,
                  smoke_runtime_from(lines, backend$runtime_strategy, roots))
  }
  failures <- c(
    failures,
    smoke_expect_lines(lines, i, opts$expect_line),
    smoke_expect_lines(lines, i, opts$expect_no_line, negate = TRUE)
  )
  if (opts$same_window_size || opts$wayland) {
    shown <- if (opts$wayland) smoke_wayland_size(lines)
    # The size is saved by the time the app has exited.
    size <- smoke_window_size(home, smoke_app_slug(backend))
    cat(sprintf("SMOKE NOTE %s: the window's saved size is %s%s\n", label,
                if (is.null(size)) "missing" else paste(size, collapse = "x"),
                if (!is.null(shown)) {
                  paste0(", and on the display ", paste(shown, collapse = "x"))
                } else {
                  ""
                }))
    if (opts$same_window_size && i == 1L) first$size <- size
    failures <- c(failures, smoke_window_size_failures(size, first$size),
                  if (opts$wayland) smoke_wayland_failures(shown, size))
  }
  if (!is.null(opts$expect_log)) {
    # The run's home holds the log file, which is whole once the
    # app has exited.
    files <- smoke_log_files(home)
    if (length(files) == 0L) {
      failures <- c(failures, paste(
        "no log file in", file.path(home, ".shinytauri", "apps", "*", "logs")
      ))
    }
    failures <- c(failures, smoke_log_failures(files, opts$expect_log))
  }
  if (!is.null(app_bundle)) {
    failures <- c(failures, smoke_bundle_changed(files_before, bundle_files()))
  }

  left <- r_left(r_before, R_EXIT_WAIT)
  if (length(left) > 0L) {
    pids <- paste(left, collapse = " ")
    may_kill <- smoke_may_kill(r_within, os == "win")
    if (opts$stop == "kill" && os != "win") {
      # A SIGKILL of the wrapper leaves R running on macOS and Linux.
      cat(sprintf("SMOKE NOTE %s: R left after a kill: %s\n", label, pids))
    } else {
      failures <- c(failures, paste0(
        "R left after the app stopped: ", pids,
        if (!may_kill) {
          ", not stopped: outside CI they may belong to other work"
        }
      ))
    }
    if (may_kill) tools::pskill(left, tools::SIGKILL)
  }
  if (!is.null(container)) {
    # Every launch must leave no container with the app's label.
    ids <- tryCatch(
      smoke_container_left(container$engine, container$slug,
                           expect_error = !is.null(opts$expect_error),
                           wait = REMOVED_WAIT),
      error = function(e) e
    )
    if (inherits(ids, "error")) {
      failures <- c(failures, paste("could not list containers:",
                                    one_line(conditionMessage(ids))))
    } else if (is.null(ids)) {
      cat(sprintf("SMOKE NOTE %s: no %s answers; left-behind check skipped\n",
                  label, container$engine))
    } else if (length(ids) > 0L) {
      failures <- c(failures, sprintf(
        "containers left with label %s: %s",
        smoke_container_label(container$slug), paste(ids, collapse = " ")
      ))
    }
  }

  writeLines(lines, file.path(out, paste0(label, ".log")))
  if (length(failures) == 0L) {
    marks <- smoke_marks(lines)
    report(paste0(
      "SMOKE PASS ", label,
      if ("app_page_finished" %in% names(marks)) {
        sprintf(" app_page_finished=%.0fms", marks[["app_page_finished"]])
      },
      # The image step's and the first-ready times.
      if (!is.null(container)) {
        times <- intersect(c("container_image", "backend_ready"), names(marks))
        paste(sprintf(" %s=%.0fms", times, marks[times]), collapse = "")
      },
      if (opts$stop == "early") {
        before <- any(grepl("received before the window; quitting", lines,
                            fixed = TRUE))
        paste0(" signal_before_window=", if (before) "yes" else "no")
      }
    ))
    return(TRUE)
  }
  report(sprintf("SMOKE FAIL %s: %s", label, paste(failures, collapse = "; ")))
  FALSE
}

wayland <- if (opts$wayland) start_wayland()
passed <- vapply(seq_len(opts$launches), launch, logical(1))
if (!is.null(wayland)) {
  wayland$process$kill_tree()
  unlink(wayland$dir, recursive = TRUE)
}
if (!all(passed)) quit(status = 1)
