# The version a Tauri CLI reports

The version a Tauri CLI reports

## Usage

``` r
tauri_cli_version(path)
```

## Arguments

- path:

  Character string. Path to `cargo-tauri`.

## Value

Character string such as `"2.13.0"`, from `cargo-tauri --version`, or
`NULL` when it exits with a non-zero status or cannot start.
