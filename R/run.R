#' Run a Tauri application for testing
#'
#' Runs a Tauri project made by [build_tauri_app()] or [export()] without
#' building its installers, for testing and debugging. It builds the app
#' with `cargo-tauri build --no-bundle`, then runs the binary from cargo's
#' output folder with the project's own `resources` folder. It returns when
#' the app's window closes.
#'
#' @details
#' The build uses the target folder that [build_tauri_app()] uses, which
#' every app with the same Tauri version and target shares, so Tauri's own
#' code does not compile again. It uses the Tauri version in the
#' project's `src-tauri/Cargo.toml` and the Rust version the app was built
#' with.
#'
#' The binary reads its resources from `SHINYTAURI_RESOURCES`, which points
#' at `<app_dir>/resources`. The build copies the resources into the shared
#' target folder too; that copy is deleted before and after each build, since
#' a bundled runtime makes it large and the binary never reads it. A copy
#' that cannot be deleted gives a warning of class
#' `shinytauri_resource_copy_left`, and the app still runs.
#'
#' With `open_devtools = TRUE` the app is built with DevTools, whatever
#' `menu.show_dev_tools` says, by passing `--features devtools` to the
#' CLI; the project's `tauri.conf.json` is not changed, so an installer
#' built from the project later has DevTools only with `menu.show_dev_tools`.
#' The app then opens DevTools when its window shows. A build with DevTools
#' and one without keep separate copies of Tauri's compiled code in the
#' shared target folder.
#'
#' @section Trying an update:
#' With `update_version = "2.0.0"` the app finds that version when it checks for
#' updates: a few seconds after it opens, unless `updates.check_on_startup` is
#' off, and with "Check for Updates..." in the Help menu. The version must be
#' newer than the app's own. A small web server on this computer offers it while
#' the app runs, and nothing is written into the project. The download then
#' fails, as there is no file behind the offer, and a copy that runs from a build
#' folder never installs anything. Trying the whole way to the new version takes
#' an installed app and a second build.
#'
#' @param app_dir Character string. Path to the Tauri application directory
#'   (the `tauri-app` subdirectory from `export()`).
#' @param port Integer. Port number for the development server. Default is
#'   3000. Accepted, but not used yet.
#' @param open_devtools Logical. Whether to build the app with DevTools and
#'   open them when its window shows. Default is TRUE.
#' @param verbose Logical. Whether to display detailed progress information. Default is TRUE.
#' @param update_version Character string or `NULL`. A version such as
#'   `"2.0.0"` runs the app against a local update feed offering that version,
#'   so the update check can be tried without publishing a release. The app must
#'   have been exported with updates on (see [enable_auto_updates()]), and the
#'   httpuv package must be installed. Default is `NULL`, a normal run.
#'
#' @return `app_dir`, invisibly, once the app's window closes. Stops with
#'   class `shinytauri_not_tauri_project` when `app_dir` holds no
#'   `src-tauri/tauri.conf.json` or no `resources/shinytauri.json`, and with
#'   class `shinytauri_app_failed` when the app exits with another status
#'   than 0. `update_version` stops with class
#'   `shinytauri_invalid_update_version` unless it is three numbers and newer
#'   than the app's own version, and with class
#'   `shinytauri_updates_not_exported` for an app without updates.
#'
#' @examplesIf interactive()
#' # Run a previously exported Tauri app
#' run_tauri_app("path/to/tauri-app")
#'
#' # See what the app does when version 2.0.0 is out
#' run_tauri_app("path/to/tauri-app", update_version = "2.0.0")
#'
#' @export
run_tauri_app <- function(app_dir, port = 3000, open_devtools = TRUE, verbose = TRUE,
                          update_version = NULL) {
  # Expand `~` once, with R's `~`, so the check and the build see one folder.
  # fs's `~` is a different folder on Windows (USERPROFILE, not R_USER).
  dir <- fs::path_abs(path.expand(app_dir))
  needed <- c(fs::path("src-tauri", "tauri.conf.json"),
              fs::path("resources", "shinytauri.json"))
  missing <- needed[!fs::file_exists(fs::path(dir, needed))]
  if (length(missing) > 0) {
    cli::cli_abort(c(
      "{.path {dir}} is not a Tauri project: it has no {.or {.file {missing}}}.",
      "i" = "Create one with {.fn build_tauri_app} or {.fn export}"
    ), class = "shinytauri_not_tauri_project")
  }
  if (!is.null(update_version)) check_update_rehearsal(dir, update_version)

  if (verbose) {
    cli::cli_h1("Running Tauri application")
    cli::cli_alert_info("App directory: {.path {dir}}")
    cli::cli_alert_info("Developer tools: {.val {if (open_devtools) 'opened at start' else 'not opened at start'}}")
  }

  cmd <- tauri_app_command(dir, verbose = verbose, open_devtools = open_devtools)

  if (!is.null(update_version)) {
    feed <- NULL
    on.exit(stop_update_feed(feed), add = TRUE)
    feed <- start_update_feed(update_version)
    cmd$env <- c(cmd$env, SHINYTAURI_UPDATE_FEED = feed$url)
    if (verbose) {
      cli::cli_alert_info("Offering version {.val {update_version}} from a local update feed at {.url {feed$url}}")
    }
  }

  if (verbose) {
    cli::cli_alert_info("Starting the app. Close its window, or press Ctrl+C, to stop it.")
  }
  result <- processx::run(cmd$command, env = cmd$env, echo = verbose,
                          error_on_status = FALSE, cleanup_tree = TRUE)
  if (!isTRUE(result$status == 0)) {
    cli::cli_abort(c(
      "The app exited with status {result$status}.",
      if (!verbose) {
        local_r_output_bullets(result$stderr, "Last lines of its output:", n = 20)
      },
      "i" = "Fix what it reports, then run it again.",
      local_r_verbose_hint(verbose)
    ), class = "shinytauri_app_failed")
  }

  invisible(app_dir)
}

#' Build a Tauri project's binary and say how to run it
#'
#' Builds the app in `app_dir` with `cargo-tauri build --no-bundle`, in the
#' target folder that [cargo_target_dir()] gives for the Tauri version in
#' `src-tauri/Cargo.toml` and this system's target. It builds with the Rust
#' named in `src-tauri/shinytauri-build.json`, the one the app was built
#' with, and with `--locked` when the project has a `Cargo.lock`. The Rust
#' toolchain, the Tauri CLI and the build tools are checked first, which on
#' Linux include the app indicator library when [project_selects_tray()].
#' Nothing is signed, so the CLI gets no credentials ([tauri_cli_env()]). The
#' copy of the resources that the build leaves in the target folder is
#' deleted before the build and after it, with [clear_resource_copy()].
#'
#' @param app_dir Character. A Tauri project directory from
#'   [build_tauri_app()].
#' @param verbose Logical. Whether to show the CLI's output.
#' @param open_devtools Logical. Whether to build with the wrapper's
#'   `devtools` feature, given to the CLI as `--features devtools`, and to
#'   have the binary open DevTools when its window shows. The project's
#'   `tauri.conf.json` is left as it is.
#' @return `list(command, env)`: `command`, the path of the release binary
#'   (with `.exe` on Windows), and `env`, the environment for
#'   [processx::run()], which sets `SHINYTAURI_RESOURCES` to the absolute
#'   path of `<app_dir>/resources`, and with `open_devtools`
#'   `SHINYTAURI_DEVTOOLS` to `"1"`.
#' @keywords internal
tauri_app_command <- function(app_dir, verbose = TRUE, open_devtools = FALSE) {
  # The binary gets SHINYTAURI_RESOURCES with no shell to expand `~`.
  app_dir <- fs::path_abs(path.expand(app_dir))
  src_tauri <- fs::path(app_dir, "src-tauri")
  toml <- paste(readLines(fs::path(src_tauri, "Cargo.toml"), warn = FALSE),
                collapse = "\n")
  version <- regmatches(toml, regexec('tauri = \\{ version = "=([^"]+)"', toml))[[1]][[2]]
  binary <- jsonlite::read_json(fs::path(src_tauri, "tauri.conf.json"))$mainBinaryName
  stamp <- fs::path(src_tauri, "shinytauri-build.json")
  v <- if (fs::file_exists(stamp)) jsonlite::read_json(stamp)$rust_version

  triple <- rust_target_triple()
  validate_rust_toolchain(triple, list(rust = list(version = v)))
  cli <- ensure_tauri_cli(verbose)
  validate_platform_build_tools(tray = project_selects_tray(app_dir))

  target_dir <- cargo_target_dir(version, triple)
  locked <- fs::file_exists(fs::path(src_tauri, "Cargo.lock"))
  # The binary reads the project's resources, never the copy that
  # tauri-build leaves in the shared target folder: clear that copy before
  # the build and when it ends, however it ends. A failed delete only warns.
  clear_resource_copy(target_dir, triple)
  on.exit(clear_resource_copy(target_dir, triple), add = TRUE)
  # Cargo's features go before `--`, which starts cargo's own arguments.
  run_tauri_cli(cli, c("build", "--no-bundle", "--ci", "--target", triple,
                       if (open_devtools) c("--features", "devtools"),
                       if (locked) c("--", "--locked")),
                app_dir,
                env = tauri_cli_env(rust_subprocess_env(rust_toolchain(v), target_dir = target_dir)),
                verbose = verbose)

  list(
    command = as.character(fs::path(target_dir, triple, "release", exe_name(binary))),
    env = c("current",
            SHINYTAURI_RESOURCES = as.character(fs::path(app_dir, "resources")),
            if (open_devtools) c(SHINYTAURI_DEVTOOLS = "1"))
  )
}

#' Whether a Tauri project builds with the tray
#'
#' @param project_dir Character. A Tauri project directory from
#'   [build_tauri_app()].
#' @return `TRUE` when `build.features` in the project's `tauri.conf.json`,
#'   which [tauri_conf()] writes, holds `"tray"`, otherwise `FALSE`.
#' @keywords internal
project_selects_tray <- function(project_dir) {
  conf <- jsonlite::read_json(fs::path(project_dir, "src-tauri", "tauri.conf.json"))
  "tray" %in% unlist(conf$build$features)
}
