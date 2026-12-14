# Find a Tauri CLI

Find a Tauri CLI

## Usage

``` r
tauri_cli_executable(version = NULL)
```

## Arguments

- version:

  Character string or `NULL`. A Tauri CLI version to look for in the
  cache only.

## Value

The path to `cargo-tauri`, or `NULL`. With `version`, the cached CLI of
that version. Otherwise the first of: the cached CLI shinytauri pins,
the newest cached CLI of the Tauri major version shinytauri uses, and
`cargo-tauri` on `PATH`.
