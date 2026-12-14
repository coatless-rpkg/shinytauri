# Move a checked Tauri CLI into the cache

Checks the CLI in `staging` first, and only then replaces
`install_path`, so a reinstall that fails leaves the working CLI in
place.

## Usage

``` r
install_staged_tauri_cli(staging, version, install_path)
```

## Arguments

- staging:

  Character string. A directory holding the new CLI, at the top or in
  `bin`.

- version:

  Character string. The version the CLI must report.

- install_path:

  Character string. Where the CLI goes; see
  [`tauri_cli_install_path()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_cli_install_path.md).

## Value

The path to `cargo-tauri` inside `install_path`. Aborts with class
`shinytauri_tauri_cli_broken` when `staging` has no `cargo-tauri`, or it
does not report `version`, and with class `shinytauri_tauri_cli_in_use`
when the CLI already in `install_path` cannot be removed.
