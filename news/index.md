# Changelog

## shinytauri 0.0.0.9000

First development version. shinytauri is forked from
[shinyelectron](https://github.com/coatless-rpkg/shinyelectron) 0.3.0
and follows it up to commit `f22d49e`. Settings live in
`_shinytauri.yml`.

- [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md),
  [`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md)
  and
  [`run_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/run_tauri_app.md)
  build and run Shiny apps as Tauri desktop apps: an `.app` and a `.dmg`
  on macOS, an installer on Windows, and an AppImage on Linux. Each
  build is for the system it runs on.
- R and Python apps work under the `shinylive`, `bundled`,
  `auto-download`, `system` and `container` strategies. `bundled` and
  `auto-download` R apps need macOS or Windows.
- Multi-app suites open on a launcher, and `CmdOrCtrl+L` returns to it.
- [`install_rust()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_rust.md)
  and
  [`install_tauri_cli()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_tauri_cli.md)
  set up the build tools without admin rights.
  [`sitrep_shinytauri()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/sitrep_shinytauri.md)
  and
  [`app_check()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/app_check.md)
  say what is missing.
- Apps can ask before they install missing packages or choose a runtime.
  R packages go into the user’s personal library where R’s own is
  read-only.
- Bioconductor packages are found and installed for the app’s version
  of R. `dependencies.r.bioconductor` pins a release or turns this off.
- Container apps build their own Docker or Podman image at first launch.
  The window names the step or the package being installed, and the
  engine’s own output goes to the log.
- `_brand.yml` sets the colors and font of the launcher, startup and
  error screens, for each app of a suite too.
- Apps keep 30 days of logs in `~/.shinytauri/apps/<slug>/logs/`, show a
  crash screen with Retry when the server ends, ask before closing while
  a server runs, and run one copy at a time. `logging.log_keep_days`
  keeps more or fewer days, or all of them.
- Links to other sites open in the browser, and downloads and web
  permissions are limited to the app’s own page.
- Apps have shinyelectron’s menus, full or `minimal`. The Help menu
  opens the documentation, the logs, Resource Usage and About.
- `tray.enabled` adds a tray icon with the app’s status.
  `tray.minimize_to_tray` and `tray.close_to_tray` hide the window
  there. On Linux, building such an app needs libayatana-appindicator3
  or libappindicator3.
- The window opens at the size and place it last had.
- An app keeps working while its window is hidden, so it can go on using
  the processor and the battery there.
- From macOS 27 on, `shinylive` apps run R on the page’s own thread, as
  a plot needs more stack than a worker has there. The window does not
  react while R computes, and
  [`readline()`](https://rdrr.io/r/base/readline.html),
  [`browser()`](https://rdrr.io/r/base/browser.html) and
  `webr::eval_js(await = TRUE)` fail. A UTF-16 text file that R
  downloads arrives there as UTF-8.
- `build.formats` adds an `msi` on Windows and a `deb` or an `rpm` on
  Linux. `installer.per_machine` installs a Windows app for all users. A
  Windows build stops before it compiles when a file of the app would
  have a path of 260 characters or more, which the installer cannot
  open. The message says how long the folder’s path may be.
- `sign = TRUE` signs apps on macOS, Windows and Linux, the bundled R or
  Python included, and notarizes macOS apps. Unsigned macOS apps get an
  ad-hoc signature.
- [`enable_auto_updates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/enable_auto_updates.md)
  lets installed apps update from GitHub Releases or a web server.
  [`generate_update_keys()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/generate_update_keys.md)
  makes the key pair that a build then needs, and
  `run_tauri_app(update_version = "2.0.0")` tries the update check.
- Not supported yet: updates from an S3 bucket or a private GitHub
  repository.
