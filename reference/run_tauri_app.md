# Run a Tauri application for testing

Runs a Tauri project made by
[`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md)
or
[`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)
without building its installers, for testing and debugging. It builds
the app with `cargo-tauri build --no-bundle`, then runs the binary from
cargo's output folder with the project's own `resources` folder. It
returns when the app's window closes.

## Usage

``` r
run_tauri_app(
  app_dir,
  port = 3000,
  open_devtools = TRUE,
  verbose = TRUE,
  update_version = NULL
)
```

## Arguments

- app_dir:

  Character string. Path to the Tauri application directory (the
  `tauri-app` subdirectory from
  [`export()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/export.md)).

- port:

  Integer. Port number for the development server. Default is 3000.
  Accepted, but not used yet.

- open_devtools:

  Logical. Whether to build the app with DevTools and open them when its
  window shows. Default is TRUE.

- verbose:

  Logical. Whether to display detailed progress information. Default is
  TRUE.

- update_version:

  Character string or `NULL`. A version such as `"2.0.0"` runs the app
  against a local update feed offering that version, so the update check
  can be tried without publishing a release. The app must have been
  exported with updates on (see
  [`enable_auto_updates()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/enable_auto_updates.md)),
  and the httpuv package must be installed. Default is `NULL`, a normal
  run.

## Value

`app_dir`, invisibly, once the app's window closes. Stops with class
`shinytauri_not_tauri_project` when `app_dir` holds no
`src-tauri/tauri.conf.json` or no `resources/shinytauri.json`, and with
class `shinytauri_app_failed` when the app exits with another status
than 0. `update_version` stops with class
`shinytauri_invalid_update_version` unless it is three numbers and newer
than the app's own version, and with class
`shinytauri_updates_not_exported` for an app without updates.

## Details

The build uses the target folder that
[`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md)
uses, which every app with the same Tauri version and target shares, so
Tauri's own code does not compile again. It uses the Tauri version in
the project's `src-tauri/Cargo.toml` and the Rust version the app was
built with.

The binary reads its resources from `SHINYTAURI_RESOURCES`, which points
at `<app_dir>/resources`. The build copies the resources into the shared
target folder too; that copy is deleted before and after each build,
since a bundled runtime makes it large and the binary never reads it. A
copy that cannot be deleted gives a warning of class
`shinytauri_resource_copy_left`, and the app still runs.

With `open_devtools = TRUE` the app is built with DevTools, whatever
`menu.show_dev_tools` says, by passing `--features devtools` to the CLI;
the project's `tauri.conf.json` is not changed, so an installer built
from the project later has DevTools only with `menu.show_dev_tools`. The
app then opens DevTools when its window shows. A build with DevTools and
one without keep separate copies of Tauri's compiled code in the shared
target folder.

## Trying an update

With `update_version = "2.0.0"` the app finds that version when it
checks for updates: a few seconds after it opens, unless
`updates.check_on_startup` is off, and with "Check for Updates..." in
the Help menu. The version must be newer than the app's own. A small web
server on this computer offers it while the app runs, and nothing is
written into the project. The download then fails, as there is no file
behind the offer, and a copy that runs from a build folder never
installs anything. Trying the whole way to the new version takes an
installed app and a second build.

## Examples

``` r
if (FALSE) { # interactive()
# Run a previously exported Tauri app
run_tauri_app("path/to/tauri-app")

# See what the app does when version 2.0.0 is out
run_tauri_app("path/to/tauri-app", update_version = "2.0.0")
}
```
