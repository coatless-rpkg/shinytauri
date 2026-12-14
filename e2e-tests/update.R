# Build versions 1.0.0 and 1.1.0 of a small app, install 1.0.0, and let it
# update itself to 1.1.0 from a local address.
#
# Usage, from the package root:
#
#   Rscript e2e-tests/update.R [options]
#
# Options:
#   --strategy <strategy>    the strategy to export with (default system)
#   --installers <names>     on Windows nsis, msi or nsis,msi (default nsis);
#                            macOS has only app, and Linux only appimage
#   --sign                   sign both versions with a certificate or key made
#                            for the run, and check the installed files'
#                            signatures too (Windows and Linux)
#   --builds <dir>           put the two projects into <dir>/1.0.0 and
#                            <dir>/1.1.0 and keep them for installers.R, with
#                            what is public of the signer (default: a
#                            temporary folder)
#   --out <dir>              where the app's output goes (default
#                            smoke-out/update)
#   --timeout <s>            the limit for each wait (default 300)
#
# The installed 1.0.0 is first offered updates that it must refuse: the file
# signed with another key, the file with one byte changed, an older version,
# and its own old file as a newer version. After each one the app quits, which
# must install nothing, and starts again. Then it is offered the real 1.1.0,
# and Restart in its dialog must install it and start it. A second fresh copy
# of 1.0.0 gets Later instead, and the quit must install it without a start.
#
# An installed copy reads none of the variables that answer dialogs, so they
# are answered from outside: with real keys on Linux (xdotool, so run this
# under xvfb-run), through UI Automation on Windows (windows.ps1), and on
# macOS through a library loaded into the app (press-button.m, for clang).
#
# The feed is http://127.0.0.1:<port>/, set as `updates.generic.url`. For an
# http address R lets that app's updater read one.
#
# On macOS and Linux the app is installed into a temporary folder and has a
# home there. Windows installers use their own folders and the real home, so
# run it there only on a machine made for tests.
#
# Each case prints `SMOKE PASS <case>` or `SMOKE FAIL <case>: <reason>`, also
# to $GITHUB_STEP_SUMMARY when that is set. The script quits with status 1
# after any failure.

pkgload::load_all(quiet = TRUE)
for (lib in c("smoke-lib.R", "installed-lib.R", "update-lib.R")) {
  source(file.path("e2e-tests", lib))
}

OLD <- "1.0.0"
NEW <- "1.1.0"
QUIET <- 10                 # s in which a quit must start nothing

os <- detect_current_platform()
opts <- update_args(commandArgs(trailingOnly = TRUE), os)
dir.create(opts$out, recursive = TRUE, showWarnings = FALSE)
out <- normalizePath(opts$out)
root <- tempfile("shinytauri-update-")
dir.create(root, mode = "0700")
root <- normalizePath(root)
builds <- if (nzchar(opts$builds)) opts$builds else file.path(root, "builds")
dir.create(builds, recursive = TRUE, showWarnings = FALSE)
builds <- normalizePath(builds)

# ---- Build both versions ----------------------------------------------------

key <- file.path(root, "update.key")
other_key <- file.path(root, "other.key")
pubkey <- generate_update_keys(key, password = TEST_PASSWORD, verbose = FALSE)
generate_update_keys(other_key, password = TEST_PASSWORD, verbose = FALSE)

# httpuv answers from a thread of its own, also while R waits.
feed <- file.path(root, "feed")
dir.create(feed)
port <- httpuv::randomPort(host = "127.0.0.1")
server <- httpuv::startServer("127.0.0.1", port, list(
  staticPaths = list("/" = httpuv::staticPath(
    feed, indexhtml = FALSE, fallthrough = FALSE,
    headers = list("Cache-Control" = "no-store")
  ))
))

signer <- if (opts$sign) make_signer(os, file.path(root, "signer"))
if (!is.null(signer)) write_signer(signer, builds)
projects <- lapply(c(old = OLD, new = NEW), function(version) {
  build_test_app(
    file.path(builds, version), version, os, opts$strategy,
    updates = list(provider = "generic", pubkey = pubkey,
                   url = sprintf("http://127.0.0.1:%d/", port),
                   auto_download = TRUE, auto_install = TRUE),
    sign = opts$sign, env = c(update_key_env(key), signer$env)
  )
})

# The signature of `file` as `version`, made with the key in `key`.
sign_update <- function(file, key, version) {
  # The signature goes beside the file, whose name must have an extension.
  work <- tempfile("to-sign-")
  dir.create(work)
  on.exit(unlink(work, recursive = TRUE), add = TRUE)
  copy <- file.path(work, basename(file))
  file.copy(file, copy)
  run_tool(ensure_tauri_cli(verbose = FALSE),
           c("signer", "sign", "--app-version", version, copy),
           env = tauri_cli_env(values = update_key_env(key)))
  readLines(paste0(copy, ".sig"), warn = FALSE)
}

# ---- Press the app's buttons ------------------------------------------------

presses <- file.path(root, "presses")
press_env <- character()
if (os == "mac") {
  presser <- file.path(root, "press-button.dylib")
  run_tool("clang", c("-fobjc-arc", "-dynamiclib", "-framework", "AppKit", "-o",
                      presser, file.path("e2e-tests", "press-button.m")))
  press_env <- c(DYLD_INSERT_LIBRARIES = presser, SMOKE_PRESS = presses)
}

output_file <- function(copy) file.path(out, paste0(copy$installer, ".out"))

start <- function(copy, version) {
  unlink(presses)
  start_as(copy, output_file(copy), version, press_env)
}

# Presses Restart or Later in the app's dialog, or chooses its Quit.
press <- function(copy, what) {
  if (os == "mac") {
    cat(if (what == "Quit") "menu:Quit" else what, "\n", sep = "",
        file = presses, append = TRUE)
  } else if (os == "linux") {
    key <- c(Restart = "Return", Later = "Escape", Quit = "ctrl+q")[[what]]
    # The window has the title that the app logged last.
    titles <- smoke_titles(readLines(output_file(copy), warn = FALSE))
    title <- utils::tail(titles[nzchar(titles)], 1)
    window <- if (what == "Quit") title else "Update Ready"
    sent <- smoke_real_key(window, key, wait = 60)
    cat(sent$lines, sep = "\n")
    stop_unless(is.null(sent$error), sent$error)
  } else {
    if (what == "Quit") {
      # Without /F this closes the window, and the app asks first.
      for (pid in app_pids(copy)) {
        processx::run("taskkill", c("/PID", pid), error_on_status = FALSE)
      }
    }
    window <- if (what == "Quit") paste("Close", TEST_NAME) else "Update Ready"
    windows_info("press", window, what)
    note("pressed ", what)
  }
}

quit_app <- function(copy) {
  press(copy, "Quit")
  wait_end(copy)
  Sys.sleep(QUIET)
  stop_unless(length(app_pids(copy)) == 0L, "The app started again after the quit")
}

# ---- The cases --------------------------------------------------------------

# The version of the installed files: on macOS and Linux only when each file
# is the one that was built.
installed_version <- function(copy) {
  if (os == "win") return(windows_info("program", copy$program)$version)
  ending <- if (os == "mac") paste0(TEST_NAME, ".app") else ".AppImage"
  files <- file_sums(copy$path)
  same <- vapply(projects, function(project) {
    identical(files, file_sums(dist_file(project, ending)))
  }, logical(1))
  if (any(same)) c(OLD, NEW)[same] else "neither"
}

expect_version <- function(copy, version) {
  wait_for(paste("Version", version, "on disk"),
           function() identical(installed_version(copy), version), copy$limit)
  if (!is.null(signer)) expect_signed(copy$program, signer, os)
}

case <- function(copy, label, body) {
  label <- paste(copy$installer, label)
  from <- length(app_log(copy$home))
  check(label, body, after = function(problem) {
    note("the app's log:\n", paste0("    ", app_log(copy$home, from), collapse = "\n"))
    if (!is.null(problem)) tryCatch(end_app(copy), error = function(e) NULL)
  })
}

# An offer that 1.0.0 must refuse, with the line that it logs.
refuses <- function(copy, label, offer, line) {
  case(copy, paste("refuses", label), function() {
    file <- file.path(feed, serve_update(projects$new, feed, copy$installer))
    offer(file)
    before <- file_sums(copy$path)
    from <- start(copy, OLD)
    wait_line(copy, from, line)
    quit_app(copy)
    wrong <- grep("^(Update downloaded|Installing )",
                  log_text(app_log(copy$home, from)), value = TRUE)
    stop_unless(length(wrong) == 0L, paste("The app logged:", wrong[1]))
    stop_unless(identical(file_sums(copy$path), before), "The installed files changed")
    stop_unless(identical(installed_version(copy), OLD), "The installed version changed")
  })
}

wait_downloaded <- function(copy, from) {
  wait_line(copy, from, "^Update available: 1\\.1\\.0$")
  wait_line(copy, from, "^Update downloaded$")
}

try_installer <- function(installer) {
  copy <- install_app(projects$old, installer,
                      file.path(root, paste0(installer, "-1")), os, opts$timeout)
  passed <- c(
    refuses(copy, "a file signed with another key", function(file) {
      edit_feed(feed, file = basename(file),
                signature = sign_update(file, other_key, NEW))
    }, "^AutoUpdater error: The signature was created with a different key "),
    refuses(copy, "a changed file", change_byte,
            "^AutoUpdater error: The signature verification failed$"),
    refuses(copy, "an older version", function(file) {
      edit_feed(feed, version = "0.9.0")
    }, "^No updates available$"),
    refuses(copy, "its own old file as a newer version", function(file) {
      old <- update_file(projects$old, installer)
      file.copy(old, file, overwrite = TRUE)
      edit_feed(feed, file = basename(file),
                signature = readLines(paste0(old, ".sig"), warn = FALSE))
    }, "^AutoUpdater error: The update was signed for version 1\\.0\\.0 but "),
    case(copy, "updates on Restart", function() {
      serve_update(projects$new, feed, installer)
      from <- start(copy, OLD)
      wait_downloaded(copy, from)
      press(copy, "Restart")
      wait_line(copy, from, "^Installing version 1\\.1\\.0$")
      wait_line(copy, from, "^Version: 1\\.1\\.0$")
      wait_line(copy, from, "^No updates available$")
      lines <- app_log(copy$home, from)
      stop_unless(identical(log_versions(lines), c(OLD, NEW)),
                  "The app did not start once as each version")
      stop_unless(sum(grepl("^Server ready on port ", log_text(lines))) == 2L,
                  "The new version's server is not ready")
      stop_unless(length(app_pids(copy)) > 0L, "The new version is not running")
      expect_version(copy, NEW)
      # The app started itself, so on macOS the library is not in it.
      if (os == "mac") end_app(copy) else quit_app(copy)
    })
  )
  # On Windows the second copy goes to the same folder.
  remove_app(copy, projects[[if (passed[[5]]) "new" else "old"]])

  copy <- install_app(projects$old, installer,
                      file.path(root, paste0(installer, "-2")), os, opts$timeout)
  quits <- case(copy, "updates at quit", function() {
    serve_update(projects$new, feed, installer)
    from <- start(copy, OLD)
    wait_downloaded(copy, from)
    press(copy, "Later")
    quit_app(copy)
    wait_line(copy, from, "^Installing version 1\\.1\\.0$")
    expect_version(copy, NEW)
    stop_unless(identical(log_versions(app_log(copy$home, from)), OLD),
                "The app started again after the quit")
    from <- start(copy, NEW)
    wait_line(copy, from, "^No updates available$")
    quit_app(copy)
  })
  remove_app(copy, projects[[if (quits) "new" else "old"]])
  c(passed, quits)
}

passed <- tryCatch(
  without_webkit_folders(os, function() {
    unlist(lapply(opts$installers, try_installer))
  }),
  error = function(e) {
    report(paste("SMOKE FAIL update:", conditionMessage(e)))
    FALSE
  }
)
httpuv::stopServer(server)
unlink(root, recursive = TRUE)
quit(status = if (all(passed)) 0L else 1L)
