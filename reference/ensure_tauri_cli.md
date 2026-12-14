# Find the pinned Tauri CLI, or install it

Builds always use the Tauri CLI shinytauri pins, never another cached
CLI or one on `PATH`. A pinned CLI that does not run, or that reports
another version, is installed again.

## Usage

``` r
ensure_tauri_cli(verbose = TRUE)
```

## Arguments

- verbose:

  Logical. Whether to print progress messages.

## Value

The path to the pinned `cargo-tauri`: the cached one when it reports the
pinned version, or else the one
[`install_tauri_cli()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/install_tauri_cli.md)
installs.
