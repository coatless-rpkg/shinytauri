# Export Shiny Application as Tauri Desktop Application

Main entry point function that wraps the conversion, building, and
optionally running of a Shiny application as a Tauri desktop
application.

## Usage

``` r
export(
  appdir,
  destdir,
  app_name = NULL,
  app_type = NULL,
  runtime_strategy = NULL,
  sign = FALSE,
  platform = NULL,
  arch = NULL,
  icon = NULL,
  overwrite = FALSE,
  build = TRUE,
  run_after = FALSE,
  open_after = FALSE,
  verbose = TRUE
)
```

## Arguments

- appdir:

  Character string. Path to the directory containing the Shiny
  application.

- destdir:

  Character string. Path to the destination directory where the Tauri
  project will be created.

- app_name:

  Character string. Display name of the application. If NULL, uses
  `app.name` from `_shinytauri.yml`, then the name of the app directory.
  Unless `app.slug` is set, this argument also gives the app's slug, its
  identity for installed copies and updates; without it the slug comes
  from the name of the app directory, never from `app.name`.

- app_type:

  Character string or NULL. Language of the Shiny app: `"r-shiny"` or
  `"py-shiny"`. If NULL (default), the type is autodetected from files
  in `appdir`. The legacy values `"r-shinylive"` and `"py-shinylive"`
  are accepted with a deprecation warning and translate to the canonical
  language plus `runtime_strategy = "shinylive"`.

- runtime_strategy:

  Character string or NULL. How R or Python reaches the end user:
  `"shinylive"`, `"bundled"`, `"system"`, `"auto-download"`, or
  `"container"`. Default `"shinylive"` when neither argument nor config
  sets one.

- sign:

  Logical. Whether to enable code signing for the built application.
  Default is FALSE, which leaves the choice to `signing.sign` in
  `_shinytauri.yml`.
  [`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md)
  says where the certificates and passwords come from.

- platform:

  Character vector. Target platforms: "win", "mac", "linux". If NULL,
  uses `build.platforms` from `_shinytauri.yml`, then the current
  platform. Tauri builds apps only for the system it runs on, so a
  target for another system stops the export unless `build = FALSE`.

- arch:

  Character vector. Target architectures: "x64", "arm64". If NULL, uses
  `build.architectures` from `_shinytauri.yml`, then the current
  architecture. Each of `platform` and `arch` replaces only its own
  list, so `platform = "win"` still builds for every architecture in
  `build.architectures`.

- icon:

  Character string. Path to application icon file, absolute or relative
  to the working directory. A PNG (1024x1024 or larger) serves every
  platform; an `.icns` file serves macOS only and an `.ico` file Windows
  only. Overrides `icon` in `_shinytauri.yml` and the `icons` entry that
  would otherwise be the app icon; their paths are relative to `appdir`.
  A build for macOS or Windows still uses `icons.mac` (an `.icns` file)
  or `icons.win` (an `.ico` file) for that system's icon.

- overwrite:

  Logical. Whether to overwrite existing output directory. Default is
  FALSE.

- build:

  Logical. Whether to build distributable packages. Default is TRUE.

- run_after:

  Logical. Whether to run the application in development mode after
  export. Default is FALSE.

- open_after:

  Logical. Whether to open the generated project directory after export.
  Default is FALSE.

- verbose:

  Logical. Whether to display detailed progress information. Default is
  TRUE.

## Value

List containing the path to the converted app and, when `build` is TRUE,
the path to the Tauri project (`tauri_app`), whose `dist` folder holds
the built app.

## Details

This is the main function of the package that orchestrates the entire
process:

- Validates the input Shiny application

- Converts the Shiny app to the specified format (shinylive by default)

- Sets up the Tauri project structure

- Optionally builds distributable packages

- Optionally runs the application for testing

## Supported Combinations

Two languages, five delivery strategies.

- `r-shiny` or `py-shiny` plus `runtime_strategy = "shinylive"`: app
  compiles to WebAssembly and runs inside the app window with no runtime
  on disk.

- `r-shiny` or `py-shiny` plus `"auto-download"`, `"bundled"`,
  `"system"`, or `"container"`: app runs against a real R or Python
  process supplied by the chosen strategy.

- `r-shiny` cannot use `"auto-download"` or `"bundled"` for Linux, since
  portable R has no Linux build: a single-app export stops with an error
  of class `shinytauri_r_runtime_unsupported` before any file is
  written, even with `build = FALSE`.

## Examples

``` r
if (FALSE) { # interactive()
# Simplest call: app_type autodetects, runtime_strategy defaults to shinylive
export(
  appdir = "path/to/shiny/app",
  destdir = "path/to/output"
)

# Run against a real R process instead of shinylive
export(
  appdir = "path/to/shiny/app",
  destdir = "path/to/output",
  runtime_strategy = "bundled"
)

# Pin language explicitly when autodetection is ambiguous
export(
  appdir = "path/to/shiny/app",
  destdir = "path/to/output",
  app_type = "r-shiny",
  runtime_strategy = "system"
)
}
```
