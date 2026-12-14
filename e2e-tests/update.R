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
# Installing and removing are cases too. After a case that failed, the app is
# removed and the next case installs it again.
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
# to $GITHUB_STEP_SUMMARY when that is set, and a failure prints the app's log
# and output, the open windows and what an installer wrote. The script quits
# with status 1 after any failure.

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

build <- function(sign, formats = test_formats(os)) {
  signer <- if (sign) make_signer(os, file.path(root, "signer"))
  projects <- lapply(c(old = OLD, new = NEW), function(version) {
    build_test_app(
      file.path(builds, version), version, os, opts$strategy,
      updates = list(provider = "generic", pubkey = pubkey,
                     url = sprintf("http://127.0.0.1:%d/", port),
                     auto_download = TRUE, auto_install = TRUE),
      sign = sign, env = c(update_key_env(key), signer$env), formats = formats
    )
  })
  if (sign) write_signer(signer, builds)
  list(projects = projects, signer = signer)
}
built <- first_that_works(c(
  if (opts$sign) list("both versions build, signed" = function() build(TRUE)),
  list("both versions build" = function() build(FALSE)),
  if (!is.null(test_formats(os))) {
    list("both versions build without the other installers" = function() {
      build(FALSE, formats = NULL)
    })
  }
))
if (is.null(built$value)) {
  httpuv::stopServer(server)
  unlink(root, recursive = TRUE)
  quit(status = 1L)
}
projects <- built$value$projects
signer <- built$value$signer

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

start <- function(copy, version) {
  unlink(presses)
  start_as(copy, version, press_env)
}

# Presses Restart or Later in the app's dialog, or chooses its Quit.
press <- function(copy, what) {
  if (os == "mac") {
    cat(if (what == "Quit") "menu:Quit" else what, "\n", sep = "",
        file = presses, append = TRUE)
  } else if (os == "linux") {
    key <- c(Restart = "Return", Later = "Escape", Quit = "ctrl+q")[[what]]
    sent <- press_in_titled(function() {
      if (what != "Quit") return("Update Ready")
      # The window has the title that the app logged last.
      titles <- smoke_titles(app_output(copy))
      utils::tail(titles[nzchar(titles)], 1)
    }, key, limit = 60)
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

# Runs `body` on an installed copy. A case that failed leaves nothing behind,
# so the next one installs 1.0.0 again.
case <- function(copy, label, body) {
  mark <- mark_app(copy)
  check(paste(copy$installer, label), function() {
    explained(copy, function(copy) {
      if (!file.exists(copy$program)) install_app(copy)
      body()
    })
  }, after = function(problem) {
    if (is.null(problem)) show_log(copy, mark) else clear_app(copy)
  })
}

# An offer that 1.0.0 must refuse, with the line that it logs.
refuses <- function(copy, label, offer, line) {
  case(copy, paste("refuses", label), function() {
    file <- file.path(feed, serve_update(projects$new, feed, copy$installer))
    offer(file)
    before <- file_sums(copy$path)
    mark <- start(copy, OLD)
    wait_line(copy, mark, line)
    quit_app(copy)
    wrong <- grep("^(Update downloaded|Installing )",
                  log_text(app_log(copy$home, mark$log)), value = TRUE)
    stop_unless(length(wrong) == 0L, paste("The app logged:", wrong[1]))
    stop_unless(identical(file_sums(copy$path), before), "The installed files changed")
    stop_unless(identical(installed_version(copy), OLD), "The installed version changed")
  })
}

wait_downloaded <- function(copy, mark) {
  wait_line(copy, mark, "^Update available: 1\\.1\\.0$")
  wait_line(copy, mark, "^Update downloaded$")
}

try_installer <- function(installer) {
  copy <- app_copy(projects, installer, file.path(root, installer), out, os,
                   opts$timeout)
  installs <- case(copy, "installs", function() {
    stop_unless(identical(installed_version(copy), OLD), "The version is not 1.0.0")
  })
  if (!installs) {
    note("no other check of ", installer, ", which did not install")
    return(FALSE)
  }
  c(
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
      mark <- start(copy, OLD)
      wait_downloaded(copy, mark)
      press(copy, "Restart")
      wait_line(copy, mark, "^Installing version 1\\.1\\.0$")
      wait_line(copy, mark, "^Version: 1\\.1\\.0$")
      wait_line(copy, mark, "^No updates available$")
      wait_for("The new version's server", function() {
        sum(grepl("^Server ready on port ", log_text(app_log(copy$home, mark$log)))) == 2L
      }, copy$limit)
      stop_unless(identical(log_versions(app_log(copy$home, mark$log)), c(OLD, NEW)),
                  "The app did not start once as each version")
      # The app prints what its window loaded. What the new version prints is
      # lost where the system starts it: macOS, and Windows' setup.
      if (os == "linux") {
        wait_for("The new version's page in the window", function() {
          last_page(app_output(copy, mark), starts = 2L)
        }, copy$limit)
      }
      stop_unless(length(app_pids(copy)) > 0L, "The new version is not running")
      expect_version(copy, NEW)
      # The app started itself, so on macOS the library is not in it.
      if (os == "mac") end_app(copy) else quit_app(copy)
    }),
    case(copy, "goes away after the update", function() remove_app(copy)),
    case(copy, "updates at quit", function() {
      serve_update(projects$new, feed, installer)
      mark <- start(copy, OLD)
      wait_downloaded(copy, mark)
      press(copy, "Later")
      quit_app(copy)
      wait_line(copy, mark, "^Installing version 1\\.1\\.0$")
      expect_version(copy, NEW)
      stop_unless(identical(log_versions(app_log(copy$home, mark$log)), OLD),
                  "The app started again after the quit")
      mark <- start(copy, NEW)
      wait_line(copy, mark, "^No updates available$")
      quit_app(copy)
    }),
    case(copy, "goes away after the update at quit", function() remove_app(copy))
  )
}

passed <- without_webkit_folders(os, function() {
  unlist(lapply(opts$installers, function(installer) {
    tryCatch(try_installer(installer), error = function(e) {
      report(sprintf("SMOKE FAIL %s: %s", installer, conditionMessage(e)))
      FALSE
    })
  }))
})
httpuv::stopServer(server)
unlink(root, recursive = TRUE)
quit(status = if (all(built$passed, passed)) 0L else 1L)
