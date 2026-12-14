# Resolve the Tauri version a build uses

Takes `dependencies.tauri.version`, or the pin in
`SHINYTAURI_DEFAULTS$runtime_versions$tauri` when it is unset;
`"latest"` asks crates.io with
[`tauri_latest_version()`](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/tauri_latest_version.md).
The version must be a full `major.minor.patch` Tauri 2 version, no older
than
[TAURI_MIN_VERSION](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/TAURI_MIN_VERSION.md):
the wrapper is written and tested for that release. The Tauri CLI is
always `SHINYTAURI_DEFAULTS$tauri_toolchain$cli`, so a crate with a
later minor version than the CLI's warns.

## Usage

``` r
resolve_tauri_build_version(config)
```

## Arguments

- config:

  Full app configuration list.

## Value

Character version string, such as `"2.13.0"`. Stops with class
`shinytauri_crates_io_failed` when the `"latest"` lookup fails,
`shinytauri_tauri_major_unsupported` for a version outside Tauri 2,
`shinytauri_invalid_tauri_version` for one that is not
`major.minor.patch`, and `shinytauri_tauri_too_old` for one below
[TAURI_MIN_VERSION](https://r-pkg.thecoatlessprofessor.com/shinytauri/reference/TAURI_MIN_VERSION.md).
Warns with class `shinytauri_tauri_cli_older` when the version's minor
is above the CLI's.
