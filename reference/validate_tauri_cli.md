# Check the Tauri CLI a build would use

Check the Tauri CLI a build would use

## Usage

``` r
validate_tauri_cli()
```

## Value

Invisibly, `list(path, version)`: the CLI that
[`tauri_cli_executable()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_cli_executable.md)
finds, and the version it reports. Aborts with class
`shinytauri_tauri_cli_not_found` when there is none, and
`shinytauri_tauri_cli_incompatible` when it reports no version or one
whose major version is not `TAURI_MAJOR`.
