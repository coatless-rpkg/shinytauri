# Set up the generated Tauri project

Copies the wrapper's source into `<output_dir>/src-tauri/`: `build.rs`,
`Info.plist` and `entitlements.plist` for macOS, `src/`, `capabilities/`
and the default `icons/`, from the crate in `inst/tauri/wrapper`.
Nothing else in that folder is copied. The build writes
`tauri.conf.json` and `Cargo.toml` for each app and copies `Cargo.lock`
only for the pinned Tauri version. The build output (`target/`, `gen/`,
`permissions/`), `examples/` and `tests/` serve only the crate's own
checks. Also creates the project's `ui/` and `resources/` folders.

## Usage

``` r
setup_tauri_project(output_dir, verbose = TRUE)
```

## Arguments

- output_dir:

  Character. The generated Tauri project directory.

- verbose:

  Logical. Whether to show progress.

## Value

`output_dir`, invisibly.
