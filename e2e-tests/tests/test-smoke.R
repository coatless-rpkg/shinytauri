testthat::local_edition(3)
source("../smoke-lib.R")

lines <- c(
  "[shinytauri] mark main_start 0ms 2026-12-05T10:00:00.000Z",
  "[shinytauri] mark window_built 30512ms",
  "[shinytauri] mark page_finished 30610ms tauri://localhost/lifecycle.html",
  "[shinytauri] ipc lifecycle_next after=null seq=4 items=4 waited=3ms phases=finding_runtime,runtime_found,starting_server,server_ready from tauri://localhost/lifecycle.html",
  "[shinytauri] [lifecycle] server_ready: R Shiny server ready",
  "[shinytauri] service workers cleared in 41ms",
  "[shinytauri] mark app_navigation 31020ms",
  "[shinytauri] mark page_finished 31890ms http://127.0.0.1:3838/",
  "[shinytauri] title shinytauri R Shiny System"
)

test_that("smoke_app_page finds the first finished app page", {
  expect_equal(smoke_app_page(lines), "http://127.0.0.1:3838/")
  expect_null(smoke_app_page(lines[1:5]))
})
test_that("smoke_page_urls lists every finished page", {
  expect_equal(smoke_page_urls(lines), c("tauri://localhost/lifecycle.html", "http://127.0.0.1:3838/"))
  expect_equal(smoke_page_urls(lines[1:2]), character(0))
})
test_that("smoke_opened and smoke_allowed_outside read the outside lines", {
  outside <- c(lines,
    "[shinytauri] Allowed outside navigation (may be a frame): https://frame.shinytauri.invalid/",
    "[shinytauri] Would open in the browser: https://link.shinytauri.invalid/",
    "[shinytauri] Opening in the browser: https://example.org/")
  expect_equal(smoke_opened(outside), "https://link.shinytauri.invalid/")
  expect_equal(smoke_allowed_outside(outside), "https://frame.shinytauri.invalid/")
  expect_equal(smoke_opened(lines), character(0))
  expect_equal(smoke_allowed_outside(lines), character(0))
})
test_that("frames read either line", {
  # macOS's proxy delegate allows a frame itself.
  expect_equal(smoke_allowed_outside(c(
    "[shinytauri] Allowed a frame navigation: https://f.invalid/",
    "[shinytauri] Allowed outside navigation (may be a frame): https://g.invalid/"
  )), c("https://f.invalid/", "https://g.invalid/"))
})
test_that("smoke_marks keeps the first time of each mark and the app page's", {
  expect_equal(smoke_marks(lines),
               c(main_start = 0, window_built = 30512, page_finished = 30610, app_navigation = 31020, app_page_finished = 31890))
})
test_that("smoke_titles and smoke_errors read their lines", {
  expect_equal(smoke_titles(lines), "shinytauri R Shiny System")
  expect_equal(smoke_errors("[shinytauri] [lifecycle] error: This app needs R packages that are not installed: x."),
               "This app needs R packages that are not installed: x.")
})
test_that("smoke_ipc_calls reads each reply", {
  empty <- "[shinytauri] ipc lifecycle_next after=5 seq=5 items=0 waited=25003ms phases= from tauri://localhost/lifecycle.html"
  calls <- smoke_ipc_calls(c(lines, empty))
  expect_equal(calls$line, c(4L, 10L))
  expect_equal(calls$after, c(NA, 5))
  expect_equal(calls$items, c(4, 0))
  expect_equal(calls$waited, c(3, 25003))
  expect_equal(calls$phases[[1]], c("finding_runtime", "runtime_found", "starting_server", "server_ready"))
  expect_equal(calls$phases[[2]], character(0))
  expect_equal(calls$url, rep("tauri://localhost/lifecycle.html", 2))
})
test_that("smoke_is_lifecycle_url drops the query and the fragment", {
  expect_equal(smoke_is_lifecycle_url(c("tauri://localhost/lifecycle.html?app=native",
                                        "http://tauri.localhost/lifecycle.html",
                                        "http://tauri.localhost/lifecycle.html#top",
                                        "tauri://localhost/launcher.html")),
               c(TRUE, TRUE, TRUE, FALSE))
})
test_that("smoke_sw_cleared wants the clear before the app navigation", {
  expect_true(smoke_sw_cleared(lines))
  expect_false(smoke_sw_cleared(lines[-6]))
  expect_false(smoke_sw_cleared(c(lines[1:5], lines[7], lines[6])))
  expect_false(smoke_sw_cleared(c(lines, "[shinytauri] service worker clear failed: no answer within 5 s")))
})

# A suite run: the launcher, each picked app's page, and the launcher
# again after each Back.
suite_answers <- paste0('[{"type":"select_app","appId":"dashboard"},{"type":"back_to_launcher"},',
                        '{"type":"select_app","appId":"about"}]')
finished <- function(ms, url) sprintf("[shinytauri] mark page_finished %dms %s", ms, url)
suite_lines <- c(
  finished(365, "tauri://localhost/launcher.html"),
  "[shinytauri] title R Shiny Demo Suite",
  finished(900, "tauri://localhost/lifecycle.html"),
  finished(1500, "http://127.0.0.1:62778/dashboard/"),
  finished(1510, "http://127.0.0.1:62778/dashboard/"),
  finished(2400, "tauri://localhost/launcher.html"),
  finished(3300, "http://127.0.0.1:3838/")
)

test_that("the app page pattern takes a sub-app's folder", {
  for (url in c("http://127.0.0.1:3838/", "http://127.0.0.1:51234/data-explorer/")) {
    expect_true(grepl(APP_PAGE_PATTERN, url), info = url)
  }
  for (url in c("http://127.0.0.1:3838/a/b/", "http://localhost:3838/", "http://127.0.0.1:3838/-x/")) {
    expect_false(grepl(APP_PAGE_PATTERN, url), info = url)
  }
})
test_that("expected pages follow the answers", {
  expect_equal(smoke_expected_pages(suite_answers, FALSE, FALSE),
               c("launcher", "app:dashboard", "launcher", "app:about"))
  expect_equal(smoke_expected_pages(NULL, TRUE, TRUE), c("launcher", "app:", "launcher"))
  expect_equal(smoke_expected_pages(suite_answers, FALSE, TRUE),
               c("launcher", "app:dashboard", "launcher", "app:about", "launcher"))
  # A prompt's answer loads no page, so the click still picks the app.
  expect_equal(smoke_expected_pages('[{"type":"install"}]', TRUE, FALSE), c("launcher", "app:"))
})
test_that("page kinds drop shell pages and repeats", {
  expect_equal(smoke_page_kinds(suite_lines), c("launcher", "app:dashboard", "launcher", "app:"))
  # Windows' shell origin.
  expect_equal(smoke_page_kinds(finished(1, "http://tauri.localhost/launcher.html")), "launcher")
  # Neither a blank page nor an outside page named launcher.html counts.
  expect_equal(smoke_page_kinds(c(finished(1, "about:blank"), finished(2, "https://example.org/launcher.html"))),
               character(0))
  expect_equal(smoke_page_kinds(lines), "app:")
})
test_that("suite progress passes in order and names a wrong order", {
  expected <- smoke_expected_pages(suite_answers, FALSE, FALSE)
  expect_equal(smoke_suite_progress(character(0), expected), list(done = FALSE, error = NULL))
  expect_equal(smoke_suite_progress(suite_lines[1:6], expected), list(done = FALSE, error = NULL))
  # An app page at / counts as any app's.
  expect_equal(smoke_suite_progress(suite_lines, expected), list(done = TRUE, error = NULL))
  about <- c(suite_lines[1:6], finished(3300, "http://127.0.0.1:62778/about/"))
  expect_equal(smoke_suite_progress(about, expected), list(done = TRUE, error = NULL))
  wrong <- c(suite_lines[1:2], finished(1500, "http://127.0.0.1:62778/about/"))
  expect_equal(smoke_suite_progress(wrong, expected), list(
    done = FALSE,
    error = "the pages loaded as launcher > app:about, not launcher > app:dashboard > launcher > app:about"
  ))
  # A click picks whichever app comes first.
  expect_equal(smoke_suite_progress(suite_lines[1:4], smoke_expected_pages(NULL, TRUE, FALSE)),
               list(done = TRUE, error = NULL))
  # A page after the last one is out of order too.
  expect_equal(smoke_suite_progress(suite_lines, expected[1:3])$error,
               "the pages loaded as launcher > app:dashboard > launcher > app:, not launcher > app:dashboard > launcher")
})
test_that("the click waits for the launcher", {
  pattern <- "^R Shiny Demo Suite$"
  titled <- c(finished(300, "tauri://localhost/lifecycle.html"), "[shinytauri] title R Shiny Demo Suite")
  expect_null(smoke_launcher_ready(titled, pattern))
  expect_equal(smoke_launcher_ready(c(titled, suite_lines[[1]]), pattern), "R Shiny Demo Suite")
  expect_null(smoke_launcher_ready(c(suite_lines[[1]], "[shinytauri] title Dashboard"), pattern))
})
test_that("the key waits for the app page, then takes the title it set", {
  expected <- smoke_expected_pages(NULL, TRUE, TRUE)
  launcher <- suite_lines[1:2]
  started <- "[shinytauri] mark page_started 1400ms http://127.0.0.1:62778/dashboard/"
  expect_null(smoke_key_title(launcher, expected))
  # A shinylive page sets its title before it finishes loading.
  live <- c(launcher, started, "[shinytauri] title Shiny App", suite_lines[[4]])
  expect_equal(smoke_key_title(live, expected), "Shiny App")
  # A Shiny server's page may set it after; the empty title of the
  # navigation came before the page started.
  native <- c(launcher, "[shinytauri] title ", started, suite_lines[[4]])
  expect_null(smoke_key_title(native, expected))
  expect_equal(smoke_key_title(c(native, "[shinytauri] title Dashboard", "[shinytauri] title Dashboard 2"), expected),
               "Dashboard 2")
  # Back at the launcher, the key's work is done.
  expect_null(smoke_key_title(c(live, suite_lines[[6]]), expected))
})
test_that("smoke_page_env reads the environment of WebKit's page processes", {
  proc <- withr::local_tempdir()
  process <- function(pid, cmdline, environ) {
    dir.create(file.path(proc, pid))
    write <- function(texts, file) {
      writeBin(unlist(lapply(texts, function(x) c(charToRaw(x), as.raw(0)))),
               file.path(proc, pid, file))
    }
    write(cmdline, "cmdline")
    write(environ, "environ")
  }
  process("10", c("/usr/bin/app", "WebKitWebProcess"), "A=1")
  expect_match(smoke_page_env("A=1", proc), "no WebKit page process")
  process("11", c("/usr/lib/webkit2gtk-4.1/WebKitWebProcess", "7", "20"),
          c("HOME=/h", "A=1"))
  expect_null(smoke_page_env("A=1", proc))
  expect_match(smoke_page_env("A=", proc), "process 11 has no A=$")
  # One whose files cannot be read.
  dir.create(file.path(proc, "12"))
  expect_null(smoke_page_env("A=1", proc))
})

test_that("smoke_stop_pids signals the AppImage's child only for a Linux bundle", {
  expect_equal(smoke_stop_pids(42L, "mac", "bundle"), 42L)
  expect_equal(smoke_stop_pids(42L, "linux", "run"), 42L)
  testthat::skip_if_not(Sys.info()[["sysname"]] == "Linux")
  p <- processx::process$new("sh", c("-c", "sleep 30 & wait"))
  withr::defer(p$kill_tree())
  Sys.sleep(0.5)
  child <- smoke_stop_pids(p$get_pid(), "linux", "bundle")
  expect_length(child, 1)
  expect_false(child == p$get_pid())
})
test_that("smoke_bundle_command finds the app in dist", {
  project <- withr::local_tempdir()
  dir.create(file.path(project, "src-tauri"))
  jsonlite::write_json(list(productName = "Smoke system", mainBinaryName = "smoke-system"),
                       file.path(project, "src-tauri", "tauri.conf.json"), auto_unbox = TRUE)
  macos <- file.path(project, "dist", "Smoke system.app", "Contents", "MacOS")
  dir.create(macos, recursive = TRUE)
  file.create(file.path(macos, "smoke-system"))
  image <- file.path(project, "dist", "Smoke system_1.0.0_amd64.AppImage")
  file.create(image)

  mac <- smoke_bundle_command(project, "mac")
  expect_equal(mac$command, file.path(macos, "smoke-system"))
  expect_equal(mac$env, "current")
  linux <- smoke_bundle_command(project, "linux")
  expect_equal(linux$command, image)
  expect_equal(linux$env[[1]], "current")
  expect_equal(linux$env[["APPIMAGE_EXTRACT_AND_RUN"]], "1")
  expect_error(smoke_bundle_command(project, "win"), "--launch run")
})
test_that("inline_scripts returns only the scripts without src", {
  html <- '<script src="bridge.js"></script>\n<script>\nvar a = 1;\n</script>'
  expect_equal(trimws(inline_scripts(html)), "var a = 1;")
})
test_that("smoke_args reads the options and fills the defaults", {
  a <- smoke_args(c("--strategy", "system", "--launch", "run"))
  expect_equal(a$app, "inst/demos/demo-single")
  expect_equal(a$timeout, 120)
  expect_equal(a$out, "smoke-out")
  expect_equal(a$launches, 1)
  expect_equal(a$stop, "close")
  expect_equal(smoke_args(c("--strategy", "system", "--launches", "2", "--stop", "kill"))[c("launches", "stop")],
               list(launches = 2, stop = "kill"))
  expect_null(a$expect_opened)
  expect_equal(smoke_args(c("--strategy", "shinylive", "--wait-line", "plot shown$"))$wait_line, "plot shown$")
  page_env <- c("--strategy", "shinylive", "--page-env", "A=1")
  expect_equal(smoke_args(page_env, "linux")$page_env, "A=1")
  expect_error(smoke_args(page_env, "mac"), "Linux only")
  expect_equal(smoke_args(c("--strategy", "system", "--expect-opened", "link", "--expect-frame", "frame"))[c("expect_opened", "expect_frame")],
               list(expect_opened = "link", expect_frame = "frame"))
  expect_equal(smoke_args(c("--strategy", "system", "--stop", "early"))$stop, "early")
  expect_error(smoke_args(c("--strategy", "system", "--stop", "later")), "--stop must be")
  expect_error(smoke_args(c("--launch", "run")), "--strategy")
})
test_that("expect-opened may repeat", {
  expect_equal(smoke_args(c("--strategy", "system", "--expect-opened", "a", "--expect-opened", "b"))$expect_opened,
               c("a", "b"))
  expect_error(smoke_args(c("--strategy", "system", "--expect-line", "x")), "needs <n>:<regex>")
})
test_that("smoke_args reads --click-at, which needs --expect-title", {
  a <- smoke_args(c("--strategy", "system", "--expect-title", "^ready$", "--click-at", "100,60"))
  expect_equal(a$click_at, c(x = 100, y = 60))
  expect_null(smoke_args(c("--strategy", "system"))$click_at)
  expect_error(smoke_args(c("--strategy", "system", "--click-at", "100,60")), "--expect-title")
  for (bad in c("100", "100,60,1", "a,b", "-1,5", "1.5,2", "")) {
    expect_error(smoke_click_point(bad), "--click-at must be")
  }
})
test_that("smoke_args takes the runtime strategies", {
  expect_equal(smoke_args(c("--strategy", "bundled"))$strategy, "bundled")
  expect_equal(smoke_args(c("--strategy", "auto-download"))$strategy, "auto-download")
  expect_equal(smoke_args(c("--strategy", "container"))$strategy, "container")
  expect_error(smoke_args(c("--strategy", "kubernetes")),
               "--strategy must be shinylive, system, bundled, auto-download or container, not kubernetes",
               fixed = TRUE)
})
test_that("smoke_args reads the engine and the container kill", {
  # A switch takes no value, so it may come last, or before another option.
  last <- smoke_args(c("--strategy", "container", "--engine", "podman", "--kill-container"))
  expect_equal(last$engine, "podman")
  expect_true(last$kill_container)
  first <- smoke_args(c("--kill-container", "--strategy", "container"))
  expect_true(first$kill_container)
  expect_equal(first$strategy, "container")
  plain <- smoke_args(c("--strategy", "container"))
  expect_equal(plain$engine, "docker")
  expect_false(plain$kill_container)
  expect_error(smoke_args(c("--strategy", "container", "--engine", "lxc")),
               "--engine must be docker or podman, not lxc", fixed = TRUE)
  for (how in c("kill", "early")) {
    expect_error(smoke_args(c("--strategy", "container", "--kill-container", "--stop", how)),
                 "--kill-container needs --stop close", fixed = TRUE)
  }
})
test_that("smoke_args reads the home, the answers and the preferences", {
  a <- smoke_args(c("--strategy", "system", "--launch", "run", "--home", "h",
                    "--answers", '[{"type":"skip_install"}]', "--prefs", '{"lib_path":"app-local"}'))
  expect_equal(a[c("home", "answers", "prefs")],
               list(home = "h", answers = '[{"type":"skip_install"}]', prefs = '{"lib_path":"app-local"}'))
  b <- smoke_args(c("--strategy", "system"))
  for (name in c("home", "answers", "prefs", "expect_line", "expect_no_line")) {
    expect_null(b[[name]])
  }
})
test_that("the home, answers and prefs need --launch run", {
  for (flag in c("--home", "--answers", "--prefs")) {
    expect_error(smoke_launch_check(smoke_args(c("--strategy", "system", flag, "x"))),
                 "--home, --answers and --prefs need --launch run", fixed = TRUE)
  }
  expect_no_error(smoke_launch_check(smoke_args(c("--strategy", "system"))))
  expect_no_error(smoke_launch_check(smoke_args(c("--strategy", "system", "--launch", "run", "--home", "x",
                                                  "--answers", "[]", "--prefs", "{}"))))
})
test_that("--expect-line repeats and needs n:regex", {
  saved <- "2:runtime_found: Using saved R: /opt/R/4\\.5\\.0/bin/Rscript"
  a <- smoke_args(c("--strategy", "system", "--launches", "2",
                    "--expect-line", "1:downloading_runtime", "--expect-no-line", "2:downloading_runtime",
                    "--expect-line", saved))
  expect_equal(a$expect_line, c("1:downloading_runtime", saved))
  expect_equal(a$expect_no_line, "2:downloading_runtime")
  expect_error(smoke_args(c("--strategy", "system", "--expect-line", "x")),
               "--expect-line needs <n>:<regex>, not x", fixed = TRUE)
  expect_error(smoke_args(c("--strategy", "system", "--expect-no-line", "1:")),
               "--expect-no-line needs <n>:<regex>, not 1:", fixed = TRUE)
  # A launch that never runs would pass its expectations unchecked.
  expect_error(smoke_args(c("--strategy", "system", "--expect-line", "2:x")),
               "--expect-line 2:x names launch 2; --launches is 1", fixed = TRUE)
  expect_error(smoke_args(c("--strategy", "system", "--expect-no-line", "0:x")),
               "--expect-no-line 0:x names launch 0; --launches is 1", fixed = TRUE)
})
test_that("probe-download waits for both files", {
  expect_true(smoke_args(c("--strategy", "system", "--launch", "run", "--probe-download"))$probe_download)
  expect_false(smoke_args(c("--strategy", "system", "--launch", "run"))$probe_download)
  expect_equal(smoke_downloads_missing(character()), c("report.csv", "link.csv"))
  report <- "[2026-12-10T00:00:00.000Z] [INFO] Download finished: /Users/x/Downloads/report.csv"
  link <- "[2026-12-10T00:00:01.000Z] [INFO] Download finished: C:\\Users\\x\\Downloads\\link.csv"
  expect_equal(smoke_downloads_missing(report), "link.csv")
  expect_equal(smoke_downloads_missing(c(report, link)), character(0))
  # A failed download, or a name that only ends like one, counts for neither.
  expect_equal(
    smoke_downloads_missing(c(
      "[2026-12-10T00:00:00.000Z] [WARN] Download failed: /Users/x/Downloads/report.csv",
      "[2026-12-10T00:00:00.000Z] [WARN] Download failed: http://127.0.0.1:3838/link.csv",
      "[2026-12-10T00:00:00.000Z] [INFO] Download finished: /Users/x/Downloads/my-report.csv"
    )),
    c("report.csv", "link.csv")
  )
})
test_that("--expect-log repeats with no launch number, and --second-launch is a switch", {
  run <- c("--strategy", "system", "--launch", "run")
  expect_equal(smoke_args(c(run, "--expect-log", "a", "--expect-log", "b"))$expect_log, c("a", "b"))
  expect_null(smoke_args(run)$expect_log)
  expect_true(smoke_args(c(run, "--second-launch"))$second_launch)
  expect_false(smoke_args(run)$second_launch)
  # A switch takes no value, so it may come before another option.
  expect_true(smoke_args(c("--second-launch", run))$second_launch)
})
test_that("smoke_log_files finds each app's log files and nothing else", {
  home <- withr::local_tempdir()
  apps <- file.path(home, ".shinytauri", "apps")
  write_at <- function(path) {
    dir.create(dirname(path), recursive = TRUE, showWarnings = FALSE)
    writeLines("x", path)
  }
  a <- file.path(apps, "a", "logs", "app-2026-12-10.log")
  b <- file.path(apps, "b", "logs", "app-2026-12-11.log")
  for (path in c(a, b,
                 file.path(apps, "a", "logs", "app-2026-12-10.log.old"),
                 file.path(apps, "a", "logs", "other.log"),
                 file.path(apps, "a", "logs", "app-2026-12.log"),
                 file.path(apps, "a", "logs", "old", "app-2026-12-09.log"),
                 file.path(apps, "a", "app-2026-12-10.log"),
                 file.path(home, ".shinytauri", "logs", "app-2026-12-10.log"))) {
    write_at(path)
  }
  expect_equal(normalizePath(smoke_log_files(home)), normalizePath(c(a, b)))
  expect_equal(smoke_log_files(withr::local_tempdir()), character(0))
})
test_that("--same-window-size compares two or more launches, and --wayland is for Linux", {
  run <- c("--strategy", "system", "--launch", "run")
  expect_false(smoke_args(run)$same_window_size)
  expect_false(smoke_args(run)$wayland)
  expect_true(smoke_args(c(run, "--launches", "2", "--same-window-size"))$same_window_size)
  # One launch would pass with nothing compared, and a bundle keeps the real home.
  expect_error(smoke_args(c(run, "--same-window-size")), "--same-window-size needs --launches 2 or more", fixed = TRUE)
  expect_error(smoke_args(c("--strategy", "system", "--launches", "2", "--same-window-size")),
               "--same-window-size and --wayland need --launch run", fixed = TRUE)
  wayland <- c(run, "--wayland")
  expect_true(smoke_args(wayland, "linux")$wayland)
  expect_error(smoke_args(wayland, "mac"), "--wayland works on Linux only", fixed = TRUE)
  expect_error(smoke_args(c(wayland, "--expect-title", "x", "--click-at", "1,1"), "linux"),
               "--wayland takes no --click-at or --key", fixed = TRUE)
  expect_error(smoke_args(c("--strategy", "system", "--wayland"), "linux"),
               "--same-window-size and --wayland need --launch run", fixed = TRUE)
})
test_that("smoke_window_size reads the size the app saved", {
  home <- withr::local_tempdir()
  expect_null(smoke_window_size(home, "app"))
  dir <- file.path(home, ".shinytauri", "apps", "app")
  dir.create(dir, recursive = TRUE)
  writeLines('{"bounds":{"x":10,"y":20,"width":1200.0,"height":800.5},"isMaximized":false}',
             file.path(dir, "window-state.json"))
  expect_equal(smoke_window_size(home, "app"), c(width = 1200, height = 800.5))
  expect_null(smoke_window_size(home, "other"))
})
test_that("a window that grows or shrinks between launches fails", {
  first <- c(width = 1200, height = 800)
  expect_equal(smoke_window_size_failures(first, first), character(0))
  expect_equal(smoke_window_size_failures(c(width = 1200, height = 846), first),
               "the window's saved size is 1200x846, and launch 1's was 1200x800")
  expect_equal(smoke_window_size_failures(c(width = 1199, height = 800), first),
               "the window's saved size is 1199x800, and launch 1's was 1200x800")
  expect_equal(smoke_window_size_failures(NULL, first), "the app saved no window size")
  # Launch 1 failed on its own when it saved none.
  expect_equal(smoke_window_size_failures(first, NULL), character(0))
})
test_that("GTK's own title bar must be on the display and not in the saved size", {
  saved <- c(width = 1200, height = 800)
  expect_equal(smoke_wayland_failures(c(width = 1200, height = 846), saved), character(0))
  # No title bar was drawn, or the app saved the whole window's size.
  for (size in list(saved, c(width = 1200, height = 846))) {
    expect_match(smoke_wayland_failures(size, size), "the saved size counts GTK's title bar, or GTK drew none", fixed = TRUE)
  }
  expect_equal(smoke_wayland_failures(saved, NULL), character(0))
  expect_equal(smoke_wayland_failures(NULL, saved),
               "the app's window said no size to the Wayland display")
})
test_that("smoke_wayland_size reads the window's last size from libwayland's lines", {
  lines <- c(
    "[1234567.890]  -> xdg_wm_base@9.get_xdg_surface(new id xdg_surface@33, wl_surface@32)",
    "[1234568.001]  -> xdg_surface@33.set_window_geometry(26, 23, 1200, 837)",
    "[shinytauri] title set_window_geometry",
    "[1234599.120]  -> xdg_surface@33.set_window_geometry(0, 0, 1200, 847)"
  )
  expect_equal(smoke_wayland_size(lines), c(width = 1200, height = 847))
  expect_null(smoke_wayland_size(lines[c(1, 3)]))
  expect_equal(smoke_is_wayland_line(lines), c(TRUE, TRUE, FALSE, TRUE))
  expect_false(any(smoke_is_wayland_line(c("[2026-12-14T04:39:36.439Z] [INFO] App starting", "[ 12.5] x"))))
})

test_that("smoke_split_wayland frees the app's lines from libwayland's", {
  # What one pipe gave when both wrote at the same time.
  lines <- c(
    "[2026-12-14T19:20:11.268Z] [INFO] Server ready on port 3838[3996584.509]  -> wl_shm@9.create_pool(",
    "new id wl_shm_pool@21, fd 33, 4452112)",
    "[3996584.600]  -> wl_shm_pool@21.create_buffer(new id wl_buffer@22[shinytauri] mark app_navigation 1561ms",
    ", 0, 1252, 889, 5008, 0)",
    "[3996588.713]  -> wl_surface@1.attach([2026-12-14T19:20:11.284Z] [ERROR] [renderer] x"
  )
  expect_equal(smoke_split_wayland(lines), c(
    "[2026-12-14T19:20:11.268Z] [INFO] Server ready on port 3838",
    "[3996584.509]  -> wl_shm@9.create_pool(",
    "new id wl_shm_pool@21, fd 33, 4452112)",
    "[3996584.600]  -> wl_shm_pool@21.create_buffer(new id wl_buffer@22",
    "[shinytauri] mark app_navigation 1561ms",
    ", 0, 1252, 889, 5008, 0)",
    "[3996588.713]  -> wl_surface@1.attach(",
    "[2026-12-14T19:20:11.284Z] [ERROR] [renderer] x"
  ))
  whole <- c("", "[shinytauri] mark main_start 0ms", "[app] [2026-12-14T19:20:11.284Z] [INFO] x",
             "[3996588.713]  -> xdg_surface@18.set_window_geometry(26, 23, 1200, 837)")
  expect_equal(smoke_split_wayland(whole), whole)
  expect_equal(smoke_split_wayland(character()), character())
})
test_that("smoke_log_failures names each pattern no line of the log matches", {
  dir <- withr::local_tempdir()
  log <- file.path(dir, "app-2026-12-10.log")
  writeLines(c("[2026-12-10T00:00:00.000Z] [INFO] App starting",
               "[2026-12-10T00:00:01.000Z] [INFO] Server ready on port 3838"), log)
  starting <- "\\[INFO\\] App starting$"
  ready <- "\\[INFO\\] Server ready on port [0-9]+$"
  expect_equal(smoke_log_failures(log, c(starting, ready)), character(0))
  writeLines("[2026-12-10T00:00:01.000Z] [INFO] Server ready on port 3838", log)
  expect_equal(smoke_log_failures(log, c(starting, ready)),
               "no line of the log file matches \\[INFO\\] App starting$")
  # Any of the files may hold a line, and a line may end in a carriage return.
  other <- file.path(dir, "app-2026-12-11.log")
  writeBin(charToRaw("[2026-12-11T00:00:00.000Z] [INFO] App starting\r\n"), other)
  expect_equal(smoke_log_failures(c(log, other), c(starting, ready)), character(0))
  expect_equal(smoke_log_failures(character(0), starting),
               "no line of the log file matches \\[INFO\\] App starting$")
})
test_that("a second launch must exit 0, say the app is running, and reach the first copy", {
  said <- "Demo App is already running."
  asked <- "[shinytauri] A second launch asked for the window"
  expect_equal(smoke_second_launch_failures(0L, said, asked, "early"), character(0))
  expect_equal(smoke_second_launch_failures(0L, c("other", said), c("[shinytauri] x", asked), "late"),
               character(0))
  each <- list(
    status = smoke_second_launch_failures(1L, said, asked, "early"),
    stdout = smoke_second_launch_failures(0L, "Demo App started.", asked, "early"),
    first = smoke_second_launch_failures(0L, said, "[shinytauri] mark main_start 0ms", "early")
  )
  for (name in names(each)) {
    expect_length(each[[name]], 1L)
    expect_match(each[[name]], "early", fixed = TRUE, info = name)
  }
  expect_match(each$status, "status 1", fixed = TRUE)
  expect_match(each$stdout, "is already running\\.$", fixed = TRUE)
  expect_match(each$first, "A second launch asked for the window", fixed = TRUE)
  # A copy that never exited, and a debug line only on the second copy's
  # own output, fail too.
  expect_match(smoke_second_launch_failures(NULL, said, asked, "late"), "late second launch did not exit within 10 s",
               fixed = TRUE)
  expect_length(smoke_second_launch_failures(0L, c(said, asked), "[shinytauri] x", "late"), 1L)
})
test_that("--key is refused off Linux and for single apps", {
  suite <- c("--app", "../../inst/demos/demo-r-app-suite", "--strategy", "shinylive")
  expect_error(smoke_args(c("--key", "ctrl+l", suite), os = "mac"), "--key works on Linux only", fixed = TRUE)
  expect_error(smoke_args(c("--key", "ctrl+l", suite)), "--key works on Linux only", fixed = TRUE)
  expect_error(smoke_args(c("--key", "ctrl+l", "--app", "../../inst/demos/demo-single", "--strategy", "system"),
                          os = "linux"),
               "--key needs a suite: it goes back to the launcher", fixed = TRUE)
  expect_equal(smoke_args(c("--key", "ctrl+l", suite), os = "linux")$key, "ctrl+l")
  expect_null(smoke_args(suite)$key)
  # A generated project is a suite's when it has an apps manifest.
  project <- withr::local_tempdir()
  expect_error(smoke_args(c("--key", "ctrl+l", "--project", project), os = "linux"),
               "--key needs a suite", fixed = TRUE)
  dir.create(file.path(project, "resources"))
  writeLines("{}", file.path(project, "resources", "apps-manifest.json"))
  expect_equal(smoke_args(c("--key", "ctrl+l", "--project", project), os = "linux")$key, "ctrl+l")
})
test_that("a suite keeps its own name", {
  expect_true(smoke_is_suite("../../inst/demos/demo-r-app-suite"))
  expect_true(smoke_is_suite("../suite-mix"))
  expect_true(smoke_is_suite("../suite-container"))
  expect_false(smoke_is_suite("../../inst/demos/demo-single"))
  one <- withr::local_tempdir()
  writeLines(c("apps:", "  - id: a", "    name: A", "    path: ./a"), file.path(one, "_shinytauri.yml"))
  expect_false(smoke_is_suite(one))
  expect_equal(smoke_app_name("../../inst/demos/demo-r-app-suite", "shinylive"), "R Shiny Demo Suite")
  expect_equal(smoke_app_name("../../inst/demos/demo-single", "system"), "Smoke demo-single system")
})
test_that("the Bioconductor and container-build smoke apps read as their rows expect", {
  expect_true(smoke_is_suite("../suite-container-build"))
  expect_equal(smoke_app_name("../suite-container-build", "container"), "Smoke Suite Container Build")
  expect_false(smoke_is_suite("../prompt-bioc"))
})
test_that("smoke_expect_lines checks one launch", {
  one <- c("[shinytauri] [lifecycle] downloading_runtime: [Runtime] Downloading R runtime... 42% (42%)",
           "[shinytauri] [lifecycle] runtime_found: Found R: /h/.shinytauri/runtimes/R-4.6.2/bin/Rscript")
  two <- one[2]
  specs <- c("1:downloading_runtime", "2:downloading_runtime")
  expect_equal(smoke_expect_lines(one, 1, specs), character(0))
  expect_equal(smoke_expect_lines(two, 2, specs), "launch 2 has no line matching downloading_runtime")
  expect_equal(smoke_expect_lines(one, 1, specs, negate = TRUE), "launch 1 has a line matching downloading_runtime")
  expect_equal(smoke_expect_lines(two, 2, specs, negate = TRUE), character(0))
  # The regex is everything after the first colon, and a Perl one.
  expect_equal(smoke_expect_lines(two, 2, "2:runtime_found: Found R: /h/\\.shinytauri/(?!venvs)"), character(0))
  expect_equal(smoke_expect_lines(one, 1, NULL), character(0))
})
test_that("the suite-mix expect-line matches the startup page of both systems", {
  # The --expect-line of rust.yaml's suite-mix row.
  spec <- "1:mark page_started [0-9]+ms (tauri://localhost|http://tauri\\.localhost)/lifecycle\\.html\\?app=native$"
  started <- function(url) paste("[shinytauri] mark page_started 12ms", url)
  for (url in c("tauri://localhost/lifecycle.html?app=native", "http://tauri.localhost/lifecycle.html?app=native")) {
    expect_equal(smoke_expect_lines(started(url), 1, spec), character(0), info = url)
  }
  for (url in c("tauri://localhost/lifecycle.html", "tauri://localhost/lifecycle.html?app=live")) {
    expect_length(smoke_expect_lines(started(url), 1, spec), 1L)
  }
})
test_that("the error lines include install_error and server_crashed", {
  errors <- c(
    "[shinytauri] [lifecycle] install_error: Failed to install notapkg123:",
    "[shinytauri] [lifecycle] server_crashed: R process exited unexpectedly (code 1)",
    "[shinytauri] [lifecycle] error: This app needs R packages that are not installed: x."
  )
  expect_equal(SMOKE_ERROR_PHASES, c("error", "install_error", "server_crashed"))
  expect_equal(smoke_error_hits(c(lines, errors)), c(rep(FALSE, length(lines)), TRUE, TRUE, TRUE))
  expect_equal(smoke_errors(c(lines, errors)), c(
    "Failed to install notapkg123:",
    "R process exited unexpectedly (code 1)",
    "This app needs R packages that are not installed: x."
  ))
  expect_true(smoke_has_error_phase(c("checking_packages", "install_error")))
  expect_false(smoke_has_error_phase("server_ready"))
  expect_false(smoke_has_error_phase(character(0)))
})
test_that("the R-left check also sees Python", {
  ps <- c(
    "  101 /Library/Frameworks/R.framework/Resources/bin/exec/R --no-echo --no-restore -e shiny::runApp('/a',port=3838)",
    "  102 /opt/homebrew/bin/python3 -m shiny run --host 127.0.0.1 --port 4321 --app-dir /a --no-dev-mode app:app",
    "  103 /bin/zsh -l",
    "  104 /usr/bin/python3 -m http.server"
  )
  asked <- new.env()
  listing <- function(text) {
    function(windows) {
      asked$windows <- windows
      text
    }
  }
  expect_equal(smoke_r_left(windows = FALSE, processes = listing(ps)), c(101L, 102L))
  expect_false(asked$windows)

  # Windows: id, name and command line, split by tabs.
  win <- c(
    "4\tSystem\t",
    "201\tRterm.exe\tC:\\R\\bin\\x64\\Rterm.exe --no-echo --no-restore --file=e2e-tests/smoke.R",
    "202\tpython.exe\tC:\\py\\python.exe -m shiny run --host 127.0.0.1 --port 4321 --app-dir C:\\a --no-dev-mode app:app",
    "203\tRscript.exe\tC:\\R\\bin\\Rscript.exe -e shiny::runApp('C:/a',port=3838)",
    "204\tpowershell.exe\tpowershell -NoProfile -Command Get-CimInstance Win32_Process",
    "205\tpython.exe\tC:\\py\\python.exe -m http.server",
    # Rscript.exe runs R in its own process, so this script's R is an
    # Rscript.exe whose command line holds no runApp().
    "206\tRscript.exe\tC:\\R\\bin\\x64\\Rscript.exe e2e-tests/smoke.R --strategy system"
  )
  expect_equal(smoke_r_left(windows = TRUE, processes = listing(win)), c(201L, 202L, 203L, 206L))
  expect_true(asked$windows)
  expect_equal(smoke_r_left(windows = TRUE, processes = listing(character(0))), integer(0))
})
test_that("on macOS and Linux the R-left check can count only one project's R and Python", {
  # Real `ps -Ao pid=,args=` lines, with shorter paths: R's `bin/R` script,
  # which Rscript runs, hands the wrapper's `-e` code on with each space as
  # `~+~`, and launch_code() writes `'` in the path as `\'`. Python gets
  # `--app-dir` as it is.
  ps <- c(
    r"[  101 /Library/Frameworks/R.framework/Resources/bin/exec/R --no-echo --no-restore -e shiny::runApp('/w/out/a/tauri-app/resources/app',~+~port~+~=~+~3838,~+~host~+~=~+~'127.0.0.1',~+~launch.browser~+~=~+~FALSE)]",
    "  102 /h/venvs/a/bin/python3 -m shiny run --host 127.0.0.1 --port 4321 --app-dir /w/out/a/tauri-app/resources/app --no-dev-mode app:app",
    "  103 /w/out/a/tauri-app/dist/A.app/Contents/Resources/resources/runtime/Python/python/bin/python3 -m shiny run --app-dir /w/out/a/tauri-app/dist/A.app/Contents/Resources/resources/app app:app",
    # Other work on the same machine.
    r"[  104 /Library/Frameworks/R.framework/Resources/bin/exec/R --no-echo --no-restore -e shiny::runApp('/elsewhere/app',~+~port~+~=~+~3838,~+~host~+~=~+~'127.0.0.1',~+~launch.browser~+~=~+~FALSE)]",
    "  105 /usr/bin/python3 -m shiny run --app-dir /w/out/a/tauri-app2/resources/app app:app",
    "  106 /bin/zsh /w/out/a/tauri-app/run.sh",
    # A project whose path holds a space and an apostrophe.
    r"[  107 /Library/Frameworks/R.framework/Resources/bin/exec/R --no-echo --no-restore -e .libPaths(c("/h/.shinytauri/libraries/b",~+~.libPaths()));~+~shiny::runApp('/w/smoke~+~out/Bob\'s~+~app/tauri-app/resources/app',~+~port~+~=~+~3838,~+~host~+~=~+~'127.0.0.1',~+~launch.browser~+~=~+~FALSE)]",
    "  108 /h/venvs/b/bin/python3 -m shiny run --host 127.0.0.1 --port 4321 --app-dir /w/smoke out/Bob's app/tauri-app/resources/app --no-dev-mode app:app"
  )
  listing <- function(windows) ps
  expect_equal(smoke_r_left(windows = FALSE, processes = listing), c(101:105, 107:108))
  expect_equal(smoke_r_left(windows = FALSE, processes = listing, within = "/w/out/a/tauri-app"), 101:103)
  # Any of several spellings of the folder.
  expect_equal(smoke_r_left(windows = FALSE, processes = listing, within = c("/nowhere", "/w/out/a/tauri-app2")), 105L)
  # The path as written names only the Python; R's spelling names the R.
  spaced <- "/w/smoke out/Bob's app/tauri-app"
  expect_equal(smoke_r_left(windows = FALSE, processes = listing, within = spaced), 108L)
  expect_equal(smoke_r_left(windows = FALSE, processes = listing, within = smoke_r_code_path(spaced)), 107L)
  expect_equal(smoke_r_left(windows = FALSE, processes = listing, within = c(spaced, smoke_r_code_path(spaced))), 107:108)
  # Windows ignores it: this script's own Rscript.exe must still count.
  win <- c(
    "201\tRscript.exe\tC:\\R\\bin\\x64\\Rscript.exe e2e-tests/smoke.R --strategy system",
    "202\tRscript.exe\tC:\\R\\bin\\Rscript.exe -e shiny::runApp('C:/elsewhere',port=3838)"
  )
  expect_equal(smoke_r_left(windows = TRUE, processes = function(windows) win, within = "C:/w"), c(201L, 202L))
})
test_that("smoke_may_kill kills only a process it can tell is this launch's, or on CI", {
  marks <- c("/w/out/a/tauri-app", "/w/out/a/tauri-app~+~x")
  # Narrowed to the project on macOS or Linux: kill, on or off CI.
  expect_true(smoke_may_kill(marks, windows = FALSE, ci = FALSE))
  expect_true(smoke_may_kill(marks, windows = FALSE, ci = TRUE))
  # A Linux bundle (no project folders) outside CI: no kill.
  expect_false(smoke_may_kill(NULL, windows = FALSE, ci = FALSE))
  # Windows ignores `within`, so every Rscript.exe counts: no kill outside CI.
  expect_false(smoke_may_kill(marks, windows = TRUE, ci = FALSE))
  expect_false(smoke_may_kill(NULL, windows = TRUE, ci = FALSE))
  # On CI the runner holds nothing else: kill.
  expect_true(smoke_may_kill(NULL, windows = FALSE, ci = TRUE))
  expect_true(smoke_may_kill(marks, windows = TRUE, ci = TRUE))
})
test_that("smoke_r_left_within names a project's folder, except for a Linux bundle", {
  dir <- withr::local_tempdir()
  withr::local_dir(dir)
  dir.create(file.path("out", "a", "tauri-app"), recursive = TRUE)
  project <- file.path("out", "a", "tauri-app")
  marks <- smoke_r_left_within(project, "mac", "run")
  expect_true(as.character(fs::path_abs(project)) %in% marks)
  expect_true(normalizePath(project) %in% marks)
  expect_true(all(startsWith(marks, "/") | grepl("^[A-Za-z]:", marks)))
  expect_equal(smoke_r_left_within(project, "mac", "bundle"), marks)
  expect_equal(smoke_r_left_within(project, "linux", "run"), marks)
  # An AppImage runs from its own folder, which names no project.
  expect_null(smoke_r_left_within(project, "linux", "bundle"))

  # A path with a space and quotes, in each spelling: as it is for Python's
  # --app-dir, and as R's command line shows it. Windows has no `"` in names.
  name <- if (.Platform$OS.type == "windows") "Bob's app" else "Bob's \"x\" app"
  spaced <- file.path("smoke out", name, "tauri-app")
  dir.create(spaced, recursive = TRUE)
  marks <- smoke_r_left_within(spaced, "mac", "run")
  for (spelling in c(as.character(fs::path_abs(spaced)), normalizePath(spaced))) {
    expect_true(spelling %in% marks)
    expect_true(smoke_r_code_path(spelling) %in% marks)
  }
})
test_that("smoke_r_code_path writes a folder as the wrapper's R shows it in ps", {
  expect_equal(smoke_r_code_path("/w/out/a/tauri-app"), "/w/out/a/tauri-app")
  expect_equal(smoke_r_code_path(r"[/w/smoke out/Bob's "x"\app]"), r"[/w/smoke~+~out/Bob\'s~+~\"x\"/app]")
  expect_equal(smoke_r_code_path(c("/a b", "/c")), c("/a~+~b", "/c"))
})
test_that("the R-left check finds a real R whose project path holds a space and quotes", {
  testthat::skip_on_os("windows")
  dir <- withr::local_tempdir()
  project <- file.path(dir, "smoke out", "Bob's \"x\" app", "tauri-app")
  app <- file.path(project, "resources", "app")
  dir.create(app, recursive = TRUE)
  # As launch_code() in r_launch.rs writes it, after a sleep, so that no app
  # ever starts: R is stopped long before.
  quoted <- gsub('"', '\\"', gsub("'", "\\'", normalizePath(app), fixed = TRUE), fixed = TRUE)
  code <- sprintf(
    "Sys.sleep(60); shiny::runApp('%s', port = 3838, host = '127.0.0.1', launch.browser = FALSE)",
    quoted
  )
  r <- processx::process$new(file.path(R.home("bin"), "Rscript"), c("-e", code))
  withr::defer(r$kill_tree())
  os <- if (Sys.info()[["sysname"]] == "Darwin") "mac" else "linux"
  within <- smoke_r_left_within(project, os, "run")
  until <- Sys.time() + 10
  repeat {
    found <- smoke_r_left(windows = FALSE, within = within)
    if (r$get_pid() %in% found || Sys.time() > until) break
    Sys.sleep(0.2)
  }
  expect_true(r$is_alive())
  expect_true(r$get_pid() %in% found)
})
test_that("smoke_backend_config and smoke_app_slug read the project's settings", {
  project <- withr::local_tempdir()
  expect_equal(smoke_backend_config(project), list())
  dir.create(file.path(project, "resources"))
  jsonlite::write_json(list(app_slug = "top", backend_config = list(runtime_strategy = "bundled", app_slug = "smoke-x")),
                       file.path(project, "resources", "shinytauri.json"), auto_unbox = TRUE)
  backend <- smoke_backend_config(project)
  expect_equal(backend$runtime_strategy, "bundled")
  expect_equal(smoke_app_slug(backend), "smoke-x")
  # As the wrapper reads it.
  for (bad in list(NULL, "", ".", "..", "a b", "a/b", 3)) {
    expect_equal(smoke_app_slug(list(app_slug = bad)), "default")
  }
})
test_that("smoke_container_app writes the engine beside the app", {
  dir <- withr::local_tempdir()
  app <- file.path(dir, "Bob's app")
  dir.create(app)
  writeLines("shiny::shinyApp(NULL, NULL)", file.path(app, "app.R"))
  out <- file.path(dir, "smoke out")

  copy <- smoke_container_app(app, out, "podman")
  expect_equal(copy, file.path(out, "src-podman", "Bob's app"))
  expect_setequal(list.files(copy, all.files = TRUE, no.. = TRUE), c("app.R", "_shinytauri.yml"))
  expect_equal(readLines(file.path(copy, "app.R")), "shiny::shinyApp(NULL, NULL)")
  expect_equal(yaml::read_yaml(file.path(copy, "_shinytauri.yml")), list(container = list(engine = "podman")))
  # The app's own folder is left as it was.
  expect_equal(list.files(app, all.files = TRUE, no.. = TRUE), "app.R")

  # A later run copies the app afresh.
  file.create(file.path(copy, "stale.R"))
  expect_equal(smoke_container_app(app, out, "podman"), copy)
  expect_setequal(list.files(copy, all.files = TRUE, no.. = TRUE), c("app.R", "_shinytauri.yml"))
})
test_that("the container copy keeps the suite's settings", {
  out <- withr::local_tempdir()
  copy <- smoke_container_app("../suite-container", out, "podman")
  config <- yaml::read_yaml(file.path(copy, "_shinytauri.yml"))
  expect_equal(config$container$engine, "podman")
  expect_equal(config$container$image, "shinytauri/smoke-demo-single-container")
  expect_equal(config$container$tag, "latest")
  expect_false(config$container$pull_on_start)
  expect_equal(config$app$name, "Smoke Suite Container")
  expect_equal(vapply(config$apps, `[[`, character(1), "id"), c("one", "two"))
  expect_true(all(file.exists(file.path(copy, "apps", c("one", "two"), "app.R"))))
  # The suite's own file is left as it was.
  expect_null(yaml::read_yaml("../suite-container/_shinytauri.yml")$container$engine)
})
test_that("smoke_container_left lists the app's containers", {
  m <- mockery::mock(list(status = 0L, stdout = "abc\ndef\n", stderr = ""),
                     list(status = 0L, stdout = "", stderr = ""))
  mockery::stub(smoke_container_left, "processx::run", m)
  expect_equal(smoke_container_left("docker", "smoke-demo-single-container"), c("abc", "def"))
  expect_equal(mockery::mock_args(m)[[1]][[1]], "docker")
  expect_equal(mockery::mock_args(m)[[1]][[2]],
               c("ps", "-a", "-q", "--filter", "label=io.shinytauri.app=smoke-demo-single-container"))
  # None left.
  expect_equal(smoke_container_left("docker", "smoke-demo-single-container"), character(0))
})
test_that("the container listing is repeated until none is left or the wait ends", {
  # (a) The engine finishes an `rm -f` the app did not wait for.
  local({
    m <- mockery::mock(list(status = 0L, stdout = "abc\n", stderr = ""),
                       list(status = 0L, stdout = "abc\n", stderr = ""),
                       list(status = 0L, stdout = "", stderr = ""))
    slept <- mockery::mock(NULL, cycle = TRUE)
    mockery::stub(smoke_container_left, "processx::run", m)
    mockery::stub(smoke_container_left, "Sys.sleep", slept)
    expect_equal(smoke_container_left("docker", "s", wait = 10), character(0))
    mockery::expect_called(m, 3)
    mockery::expect_called(slept, 2)
    expect_equal(mockery::mock_args(slept)[[1]][[1]], 0.5)
  })
  # (b) A container still listed when the wait ends is reported.
  local({
    t0 <- as.POSIXct("2026-12-08 12:00:00", tz = "UTC")
    m <- mockery::mock(list(status = 0L, stdout = "abc\n", stderr = ""), cycle = TRUE)
    slept <- mockery::mock(NULL, cycle = TRUE)
    mockery::stub(smoke_container_left, "processx::run", m)
    mockery::stub(smoke_container_left, "Sys.sleep", slept)
    mockery::stub(smoke_container_left, "Sys.time",
                  mockery::mock(t0, t0 + 4, t0 + 9, t0 + 10))
    expect_equal(smoke_container_left("docker", "s", wait = 10), "abc")
    mockery::expect_called(m, 3)
    mockery::expect_called(slept, 2)
  })
  # (c) A listing that fails while waiting stops at once.
  local({
    m <- mockery::mock(list(status = 0L, stdout = "abc\n", stderr = ""),
                       list(status = 1L, stdout = "", stderr = "boom"))
    mockery::stub(smoke_container_left, "processx::run", m)
    mockery::stub(smoke_container_left, "Sys.sleep", mockery::mock(NULL, cycle = TRUE))
    expect_error(smoke_container_left("docker", "s", wait = 10), "boom", fixed = TRUE)
  })
  # (d) With no wait, the first listing is the answer.
  local({
    m <- mockery::mock(list(status = 0L, stdout = "abc\n", stderr = ""), cycle = TRUE)
    slept <- mockery::mock(NULL, cycle = TRUE)
    mockery::stub(smoke_container_left, "processx::run", m)
    mockery::stub(smoke_container_left, "Sys.sleep", slept)
    expect_equal(smoke_container_left("docker", "s"), "abc")
    mockery::expect_called(m, 1)
    mockery::expect_called(slept, 0)
  })
})
test_that("a failed container listing stops", {
  m <- mockery::mock(list(status = 1L, stdout = "", stderr = "boom"),
                     list(status = -9L, stdout = "", stderr = "", timeout = TRUE))
  mockery::stub(smoke_container_left, "processx::run", m)
  expect_error(smoke_container_left("docker", "s"), "boom", fixed = TRUE)
  expect_error(smoke_container_left("docker", "s"), "no answer within 30 s", fixed = TRUE)
})
test_that("no engine means no left-behind check for an expected error", {
  # (a) No engine on the PATH: nothing runs.
  local({
    m <- mockery::mock()
    mockery::stub(smoke_container_left, "Sys.which", "")
    mockery::stub(smoke_container_left, "processx::run", m)
    expect_null(smoke_container_left("docker", "s", expect_error = TRUE))
    mockery::expect_called(m, 0)
  })
  # (b) `info` fails, (c) it cannot start, (d) it takes too long: no listing.
  only_info <- function(m) {
    mockery::stub(smoke_container_left, "Sys.which", "/x/docker")
    mockery::stub(smoke_container_left, "processx::run", m)
    expect_null(smoke_container_left("docker", "s", expect_error = TRUE))
    mockery::expect_called(m, 1)
    expect_equal(mockery::mock_args(m)[[1]][[1]], "docker")
    expect_equal(mockery::mock_args(m)[[1]][[2]], "info")
  }
  only_info(mockery::mock(list(status = 1L, stdout = "", stderr = "failed to connect")))
  only_info(mockery::mock(stop("cannot start processx process")))
  only_info(mockery::mock(list(status = -9L, stdout = "", stderr = "", timeout = TRUE)))
  # (e) An engine that answers is asked, as for any launch.
  local({
    m <- mockery::mock(list(status = 0L, stdout = "Server: ...\n", stderr = ""),
                       list(status = 0L, stdout = "abc\n", stderr = ""))
    mockery::stub(smoke_container_left, "Sys.which", "/x/docker")
    mockery::stub(smoke_container_left, "processx::run", m)
    expect_equal(smoke_container_left("docker", "s", expect_error = TRUE), "abc")
    expect_equal(mockery::mock_args(m)[[2]][[2]], c("ps", "-a", "-q", "--filter", "label=io.shinytauri.app=s"))
  })
})
test_that("smoke_container_kill kills the running containers", {
  m <- mockery::mock(list(status = 0L, stdout = "abc\n", stderr = ""),
                     list(status = 0L, stdout = "abc\n", stderr = ""))
  mockery::stub(smoke_container_kill, "processx::run", m)
  expect_equal(smoke_container_kill("podman", "s"), "abc")
  args <- mockery::mock_args(m)
  expect_length(args, 2)
  expect_equal(args[[1]][[1]], "podman")
  expect_equal(args[[1]][[2]], c("ps", "-q", "--filter", "label=io.shinytauri.app=s", "--filter", "status=running"))
  expect_equal(args[[2]][[1]], "podman")
  expect_equal(args[[2]][[2]], c("kill", "abc"))

  # A failed command stops with what the engine said, on one line.
  m <- mockery::mock(list(status = 125L, stdout = "", stderr = "Error: no such\ncontainer\n"))
  mockery::stub(smoke_container_kill, "processx::run", m)
  expect_error(smoke_container_kill("podman", "s"), "Error: no such container", fixed = TRUE)
})
test_that("smoke_fresh_home empties the home, writes the preferences and gives a full path", {
  dir <- withr::local_tempdir()
  withr::local_dir(dir)
  dir.create(file.path("h", "old"), recursive = TRUE)
  home <- smoke_fresh_home("h", "smoke-prompt-r-system", prefs = '{"lib_path":"app-local"}')
  expect_equal(home, normalizePath(file.path(dir, "h")))
  expect_equal(list.files(home, all.files = TRUE, no.. = TRUE), ".shinytauri")
  expect_equal(readLines(file.path(home, ".shinytauri", "apps", "smoke-prompt-r-system", "preferences.json")),
               '{"lib_path":"app-local"}')
  expect_equal(list.files(smoke_fresh_home("h", "x"), all.files = TRUE, no.. = TRUE), character(0))
  expect_equal(smoke_fresh_home(file.path("new", "home"), "x"), normalizePath(file.path(dir, "new", "home")))

  # A home that holds a folder to keep is never deleted.
  dir.create("project")
  expect_error(smoke_fresh_home(".", "x", keep = c("the project" = file.path(dir, "project"))),
               "--home must be a folder of its own, not ", fixed = TRUE)
  expect_error(smoke_fresh_home("project", "x", keep = c("the project" = file.path(dir, "project"))),
               "which holds the project", fixed = TRUE)
  expect_true(dir.exists("project"))
  expect_true(dir.exists("h"))
})
test_that("the runtime must come from the project or the home", {
  project <- withr::local_tempdir()
  home <- withr::local_tempdir()
  roots <- smoke_runtime_roots(project, home, "run", "mac")
  expect_equal(roots, c(project, home))
  outside_of <- function(path) sprintf("runtime_found names %s, outside %s, %s", path, project, home)

  # The runtimes exist when the smoke checks them: normalizePath() resolves
  # only paths that exist, and the temp folder is a link on macOS.
  touch <- function(path) {
    dir.create(dirname(path), recursive = TRUE, showWarnings = FALSE)
    file.create(path)
    path
  }

  # auto-download: the first `Found R` or `Found Python` status names the path.
  found <- function(lang, path) sprintf("[shinytauri] [lifecycle] runtime_found: Found %s: %s", lang, path)
  inside <- touch(file.path(home, ".shinytauri", "runtimes", "R-4.6.2", "bin", "Rscript"))
  expect_null(smoke_runtime_from(c(lines, found("R", inside)), "auto-download", roots))
  python3 <- touch(file.path(home, ".shinytauri", "runtimes", "Python-3.14.10", "python", "bin", "python3"))
  expect_null(smoke_runtime_from(found("Python", python3), "auto-download", roots))
  expect_equal(smoke_runtime_from(c(found("R", "/usr/local/bin/Rscript"), found("R", inside)), "auto-download", roots),
               outside_of("/usr/local/bin/Rscript"))
  expect_equal(smoke_runtime_from(lines, "auto-download", roots), outside_of("nothing"))
  # A verbatim Windows path is read without its \\?\.
  expect_null(smoke_runtime_from(found("R", paste0("\\\\?\\", inside)), "auto-download", roots))

  # bundled: the DEBUG line beside the status names the full path.
  rscript <- touch(file.path(project, "resources", "runtime", "R", "portable-r-4.6.2", "bin", "Rscript"))
  status <- "[shinytauri] [lifecycle] runtime_found: Found bundled R: portable-r-4.6.2"
  expect_null(smoke_runtime_from(c(status, paste0("[shinytauri] Found bundled R: ", rscript)), "bundled", roots))
  python <- c("[shinytauri] [lifecycle] runtime_found: Found bundled Python",
              "[shinytauri] Found bundled Python: /opt/python/bin/python3")
  expect_equal(smoke_runtime_from(python, "bundled", roots), outside_of("/opt/python/bin/python3"))
  expect_equal(smoke_runtime_from(status, "bundled", roots), outside_of("nothing"))

  # Other strategies are not checked.
  for (strategy in list("system", "shinylive", NULL)) {
    expect_null(smoke_runtime_from(found("R", "/usr/local/bin/Rscript"), strategy, roots))
  }

  # A relative root matches the full path of a file under it.
  dir <- withr::local_tempdir()
  withr::local_dir(dir)
  touch(file.path("smoke-out", "x", "bin", "Rscript"))
  expect_null(smoke_runtime_from(found("R", file.path(dir, "smoke-out", "x", "bin", "Rscript")), "auto-download",
                                 file.path("smoke-out", "x")))

  # A bundle launch also takes the real home's runtimes and, on Linux, the
  # folder the AppImage runtime extracts into.
  real <- file.path(Sys.getenv("HOME"), ".shinytauri", "runtimes")
  expect_equal(smoke_runtime_roots(project, NULL, "bundle", "mac"), c(project, real))
  withr::local_envvar(TMPDIR = NA)
  image <- withr::local_tempfile(lines = "not really an AppImage")
  md5 <- unname(tools::md5sum(image))
  expect_match(md5, "^[0-9a-f]{32}$")
  linux <- smoke_runtime_roots(project, NULL, "bundle", "linux", image = image)
  expect_equal(linux, c(project, real, paste0("/tmp/appimage_extracted_", md5)))
  debug <- paste0("[shinytauri] Found bundled Python: /tmp/appimage_extracted_", md5,
                  "/usr/lib/smoke-py-min-bundled/runtime/Python/python/bin/python3")
  expect_null(smoke_runtime_from(debug, "bundled", linux))
  expect_match(smoke_runtime_from(debug, "bundled", c(project, real)), "^runtime_found names /tmp/appimage_extracted_")
})
test_that("a changed app bundle fails the launch", {
  before <- c("Contents/Info.plist", "Contents/MacOS/smoke", "Contents/Resources/x/app.py")
  after <- c(before, "Contents/Resources/x/__pycache__/a.pyc")
  expect_null(smoke_bundle_changed(before, rev(before)))
  expect_equal(smoke_bundle_changed(before, after),
               "the app bundle changed during the launch: Contents/Resources/x/__pycache__/a.pyc")
  expect_equal(smoke_bundle_changed(after, before),
               "the app bundle changed during the launch: Contents/Resources/x/__pycache__/a.pyc")
  many <- sprintf("Contents/Resources/new-%02d", 1:12)
  expect_equal(smoke_bundle_changed(before, c(before, many)),
               paste("the app bundle changed during the launch:", paste(many[1:10], collapse = ", ")))
})
test_that("smoke_ready_title gives the first title that matches", {
  titles <- c("[shinytauri] title ipc-probe: waiting",
              "[shinytauri] title ipc-probe: refused refused",
              "[shinytauri] title ipc-probe: link clicked (trusted)")
  pattern <- "^ipc-probe: (refused|no-internals) (refused|no-internals)$"
  expect_equal(smoke_ready_title(titles, pattern), "ipc-probe: refused refused")
  expect_null(smoke_ready_title(titles[1], pattern))
})
test_that("ere_quote makes a pattern that matches the title literally", {
  title <- "a.b (c)|d [e]* ^$ \\ {2}+?"
  quoted <- paste0("^", ere_quote(title), "$")
  # R's default regular expressions are POSIX extended ones, as xdotool's.
  expect_true(grepl(quoted, title))
  expect_false(grepl(quoted, "aXb (c)|d [e]* ^$ \\ {2}+?"))
  expect_false(grepl(quoted, paste0(title, "x")))
})
# What processx::run returns for an xdotool command.
answer <- function(stdout = "", status = 0L, stderr = "", timeout = FALSE) {
  list(status = status, stdout = stdout, stderr = stderr, timeout = timeout)
}
# A stand-in for processx::run that records each xdotool command and gives
# the answer named after its first argument.
fake_xdotool <- function(answers) {
  seen <- new.env()
  seen$calls <- list()
  run <- function(command, args, error_on_status, timeout) {
    expect_equal(command, "xdotool")
    expect_false(error_on_status)
    seen$calls <- c(seen$calls, list(args))
    seen$timeout <- timeout
    got <- answers[[args[[1]]]]
    if (is.function(got)) got() else got
  }
  list(run = run, seen = seen)
}

test_that("smoke_real_click finds the window, then moves there and clicks with a real button event", {
  works <- list(
    search = answer("4194307\n"),
    getwindowgeometry = answer("Window 4194307\n  Position: 0,0 (screen: 0)\n  Geometry: 1200x800\n"),
    mousemove = answer(),
    getmouselocation = answer("x:100 y:60 screen:0 window:4194307\n")
  )
  x <- fake_xdotool(works)
  click <- smoke_real_click("ipc-probe: refused refused", c(x = 100, y = 60), wait = 3, run = x$run)
  expect_null(click$error)
  expect_equal(x$seen$calls[[1]], c("search", "--sync", "--onlyvisible", "--name", "^ipc-probe: refused refused$"))
  # No --window on `click`: with one, xdotool would use XSendEvent, which GTK ignores.
  expect_equal(x$seen$calls[[3]], c("mousemove", "--window", "4194307", "100", "60", "sleep", "0.2", "click", "1"))
  expect_equal(x$seen$timeout, 3)
  expect_equal(click$lines, c(
    "SMOKE CLICK window 4194307 titled 'ipc-probe: refused refused' (found: 4194307)",
    "SMOKE CLICK Window 4194307 Position: 0,0 (screen: 0) Geometry: 1200x800",
    "SMOKE CLICK at 100,60 in window 4194307: exit 0",
    "SMOKE CLICK pointer after: x:100 y:60 screen:0 window:4194307"
  ))

  # No window within the wait: no click.
  x <- fake_xdotool(modifyList(works, list(search = answer(status = -9L, timeout = TRUE))))
  click <- smoke_real_click("ipc-probe: refused refused", c(x = 100, y = 60), wait = 3, run = x$run)
  expect_equal(click$error, "no visible window titled 'ipc-probe: refused refused' within 3 s")
  expect_equal(click$lines, paste("SMOKE CLICK", click$error))
  expect_length(x$seen$calls, 1)

  x <- fake_xdotool(modifyList(works, list(mousemove = answer(status = 1L, stderr = "XTEST missing\n"))))
  click <- smoke_real_click("t", c(x = 1, y = 2), run = x$run)
  expect_equal(click$error, "xdotool could not click (exit 1): XTEST missing")
  expect_match(click$lines[[3]], "at 1,2 in window 4194307: exit 1", fixed = TRUE)

  x <- fake_xdotool(list(search = function() stop("cannot start xdotool")))
  click <- smoke_real_click("t", c(x = 1, y = 2), wait = 3, run = x$run)
  expect_equal(click$error, "xdotool search failed: cannot start xdotool")

  # A search that fails at once is not a window that never showed.
  x <- fake_xdotool(list(search = answer(status = 1L, stderr = "Can't open display\n")))
  click <- smoke_real_click("t", c(x = 1, y = 2), wait = 3, run = x$run)
  expect_equal(click$error, "xdotool search failed: Can't open display")
  expect_length(x$seen$calls, 1)

  testthat::skip_if_not(Sys.info()[["sysname"]] == "Linux")
  testthat::skip_if(!nzchar(Sys.which("xdotool")) || !nzchar(Sys.getenv("DISPLAY")),
                    "needs xdotool and an X display")
  began <- Sys.time()
  click <- smoke_real_click("no window has this title 7f3a", c(x = 1, y = 1), wait = 1)
  expect_match(click$error, "no visible window titled 'no window has this title 7f3a' within 1 s", fixed = TRUE)
  expect_lt(as.numeric(difftime(Sys.time(), began, units = "secs")), 5)
})
test_that("the real key focuses the window, then presses", {
  works <- list(search = answer("4194307\n"), windowfocus = answer(), key = answer())
  x <- fake_xdotool(works)
  key <- smoke_real_key("Shiny App", "ctrl+l", wait = 3, run = x$run)
  expect_null(key$error)
  expect_equal(x$seen$calls, list(
    c("search", "--sync", "--onlyvisible", "--name", "^Shiny App$"),
    c("windowfocus", "--sync", "4194307"),
    # No --window: with one, xdotool would use XSendEvent, which toolkits
    # may ignore.
    c("key", "--clearmodifiers", "ctrl+l")
  ))
  expect_equal(x$seen$timeout, 3)
  expect_equal(key$lines, c(
    "SMOKE KEY window 4194307 titled 'Shiny App' (found: 4194307)",
    "SMOKE KEY focus window 4194307: exit 0",
    "SMOKE KEY ctrl+l in window 4194307: exit 0"
  ))

  # No window within the wait: no key.
  x <- fake_xdotool(modifyList(works, list(search = answer(status = -9L, timeout = TRUE))))
  key <- smoke_real_key("Shiny App", "ctrl+l", wait = 3, run = x$run)
  expect_equal(key$error, "no visible window titled 'Shiny App' within 3 s")
  expect_equal(key$lines, paste("SMOKE KEY", key$error))
  expect_length(x$seen$calls, 1)

  # A window that does not take the focus gets no key.
  x <- fake_xdotool(modifyList(works, list(windowfocus = answer(status = 1L, stderr = "XSetInputFocus failed\n"))))
  key <- smoke_real_key("t", "ctrl+l", run = x$run)
  expect_equal(key$error, "xdotool could not focus window 4194307 (exit 1): XSetInputFocus failed")
  expect_length(x$seen$calls, 2)

  x <- fake_xdotool(modifyList(works, list(key = answer(status = 1L, stderr = "Invalid key sequence\n"))))
  key <- smoke_real_key("t", "ctrl+l", run = x$run)
  expect_equal(key$error, "xdotool could not press ctrl+l (exit 1): Invalid key sequence")
  expect_equal(key$lines[[3]], "SMOKE KEY ctrl+l in window 4194307: exit 1")
})
test_that("the page script check writes all three scripts", {
  dir <- withr::local_tempdir()
  scripts <- file.path(dir, c("lifecycle.js", "launcher.js", "suite-lifecycle.js"))
  rscript <- file.path(R.home("bin"), "Rscript")
  res <- processx::run(rscript, c("e2e-tests/check-page-script.R", scripts), wd = "../..",
                       error_on_status = FALSE, timeout = 120)
  expect_equal(res$status, 0L, info = res$stderr)
  expect_true(all(file.exists(scripts)))
  read <- function(path) paste(readLines(path, warn = FALSE, encoding = "UTF-8"), collapse = "\n")
  expect_match(read(scripts[[1]]), "lifecycle", fixed = TRUE)
  expect_match(read(scripts[[1]]), "var appThemes = {};", fixed = TRUE)
  expect_false(grepl("var apps =", read(scripts[[1]]), fixed = TRUE))
  expect_match(read(scripts[[2]]), "var apps =", fixed = TRUE)
  # A suite's startup page holds both apps' themes: a dark brand and the
  # default colours.
  suite <- read(scripts[[3]])
  expect_match(suite, 'var appThemes = {"app-one":{', fixed = TRUE)
  expect_match(suite, '"background":"#1a1a2e"', fixed = TRUE)
  expect_match(suite, '"app-two":{"background":"#f8fafc"', fixed = TRUE)

  # One path is not enough.
  res <- processx::run(rscript, c("e2e-tests/check-page-script.R", scripts[[1]]), wd = "../..",
                       error_on_status = FALSE, timeout = 120)
  expect_false(res$status == 0L)
  expect_match(res$stderr,
               "Usage: Rscript e2e-tests/check-page-script.R <lifecycle.js> <launcher.js> <suite-lifecycle.js>",
               fixed = TRUE)
})
test_that("stall.sh skips the experiment when there is no app to launch", {
  testthat::skip_on_os("windows")
  dir <- withr::local_tempdir()
  # Stand-ins for the commands that act on the system, in case the guard
  # ever lets a run through.
  stubs <- file.path(dir, "stubs")
  dir.create(stubs)
  for (name in c("sudo", "pgrep", "xvfb-run", "systemctl", "journalctl", "dbus-run-session")) {
    writeLines(c("#!/bin/sh", "exit 0"), file.path(stubs, name))
    Sys.chmod(file.path(stubs, name), "755")
  }
  command_file <- function(name, command) {
    path <- file.path(dir, name)
    jsonlite::write_json(list(command = command, resources = "resources"), path,
                         auto_unbox = TRUE, null = "null")
    path
  }
  files <- c(file.path(dir, "missing.json"),
             command_file("null.json", NULL),
             command_file("empty.json", ""),
             command_file("absent.json", file.path(dir, "no-app")))
  out <- file.path(dir, "out")
  for (file in files) {
    res <- processx::run("bash", c("../stall.sh", file, out),
                         env = c("current", PATH = paste(stubs, Sys.getenv("PATH"), sep = ":")),
                         error_on_status = FALSE, timeout = 20)
    expect_equal(res$status, 0L)
    expect_match(res$stdout, "skipping the stall experiment", fixed = TRUE)
    expect_false(dir.exists(out))
  }
})
