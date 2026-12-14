# Build a Tauri project's binary and say how to run it

Builds the app in `app_dir` with `cargo-tauri build --no-bundle`, in the
target folder that
[`cargo_target_dir()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/cargo_target_dir.md)
gives for the Tauri version in `src-tauri/Cargo.toml` and this system's
target. It builds with the Rust named in
`src-tauri/shinytauri-build.json`, the one the app was built with, and
with `--locked` when the project has a `Cargo.lock`. The Rust toolchain,
the Tauri CLI and the build tools are checked first, which on Linux
include the app indicator library when
[`project_selects_tray()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/project_selects_tray.md).
Nothing is signed, so the CLI gets no credentials
([`tauri_cli_env()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_cli_env.md)).
The copy of the resources that the build leaves in the target folder is
deleted before the build and after it, with
[`clear_resource_copy()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/clear_resource_copy.md).

## Usage

``` r
tauri_app_command(app_dir, verbose = TRUE, open_devtools = FALSE)
```

## Arguments

- app_dir:

  Character. A Tauri project directory from
  [`build_tauri_app()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/build_tauri_app.md).

- verbose:

  Logical. Whether to show the CLI's output.

- open_devtools:

  Logical. Whether to build with the wrapper's `devtools` feature, given
  to the CLI as `--features devtools`, and to have the binary open
  DevTools when its window shows. The project's `tauri.conf.json` is
  left as it is.

## Value

`list(command, env)`: `command`, the path of the release binary (with
`.exe` on Windows), and `env`, the environment for
[`processx::run()`](http://processx.r-lib.org/reference/run.md), which
sets `SHINYTAURI_RESOURCES` to the absolute path of
`<app_dir>/resources`, and with `open_devtools` `SHINYTAURI_DEVTOOLS` to
`"1"`.
